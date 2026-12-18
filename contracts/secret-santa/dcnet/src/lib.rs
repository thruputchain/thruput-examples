//! Anonymous broadcast: each of `n` members publishes one secret message, and everyone learns the
//! set of messages, but not who sent which. This is a DC-net ("dining cryptographers network")
//! with power sums, as in DiceMix (Ruffing, Moreno-Sanchez and Kate, 2017).
//!
//! Messages are Ristretto255 scalars. A member posts `n` values, one for each *slot* `k` from 1
//! to `n`:
//!
//! ```text
//! posted[k] = message^k + mask[k]
//! ```
//!
//! Each pair of members shares a secret (from a Diffie–Hellman exchange), and derives from it a
//! [`pad`] for every slot. In each pair, one member adds the pad to its mask, and the other
//! subtracts it, so when every member's posts are added up, the pads cancel. What is left in
//! slot `k` is the `k`-th power sum of the messages:
//!
//! ```text
//! sum[k] = m_1^k + m_2^k + ... + m_n^k
//! ```
//!
//! Each post on its own is uniformly random to anyone who lacks the member's shared secrets, and
//! the sums say nothing about which member sent which message. They do fix the set of messages,
//! though: `n` power sums determine `n` numbers uniquely (by Newton's identities), so anyone can
//! [`solve`] for the messages, and anyone can check a claimed solution with [`sums_match`],
//! which is cheap. A contract only ever checks.
//!
//! Posts add, so a contract can collect them in counters that concurrent transactions only
//! increase. A scalar is 253 bits, and a contract counter holds 127, so a post is [`split`] into
//! [`LIMBS`] limbs of 96 bits, each added to its own counter, and the totals are [`join`]ed back.
//!
//! What this crate does not do: exchange the keys, collect the posts, or deal with a member who
//! posts something other than powers of one message (a *jammer*). Such a post makes the sums
//! unsolvable — or, about one time in `n!`, solvable to made-up messages, so members must
//! confirm a solution before it counts. Either way, the members must then reveal their exchange
//! keys so that everyone can check everyone else's post with [`is_contribution`]. The Secret
//! Santa contract does all of this.

#![no_std]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use curve25519_dalek::scalar::Scalar;

/// How many counters a scalar is split across.
pub const LIMBS: usize = 3;

/// The bits each limb of [`split`] holds. Three limbs of 96 bits hold any scalar, and a counter's
/// 127 bits hold the sum of 2³¹ of them.
pub const LIMB_BITS: u32 = 96;

const PAD_DOMAIN: &[u8; 16] = b"dcnet.pad.v1\0\0\0\0";

// What a pad hashes: the domain, the pair's secret, the session, the slot, and which half of the
// 512 bits this hash is.
const SHARED_AT: usize = PAD_DOMAIN.len();
const SESSION_AT: usize = SHARED_AT + 32;
const SLOT_AT: usize = SESSION_AT + 32;
const HALF_AT: usize = SLOT_AT + 4;
const PAD_INPUT_BYTES: usize = HALF_AT + 1;

/// One member's secret shared with another member, and whether this member adds the pad derived
/// from it (the other one subtracts it).
#[derive(Clone, Copy, Debug)]
pub struct Peer {
    /// The pair's Diffie–Hellman secret: each member's private key times the other's public key.
    pub shared: [u8; 32],
    /// Whether this member adds the pair's pads. Exactly one member of each pair does, and the
    /// other subtracts them; which one is the caller's convention.
    pub adds: bool,
}

/// The pad that two members who share `shared` put in `slot` of `session`, one adding it and the
/// other subtracting it.
///
/// Uniform over the scalars: 512 bits of hash reduced modulo the group order. `hash` is SHA-256,
/// from the chain's syscall in a contract and from a library in a client.
pub fn pad(
    hash: &impl Fn(&[u8]) -> [u8; 32],
    shared: &[u8; 32],
    session: &[u8; 32],
    slot: u32,
) -> Scalar {
    let mut input = [0u8; PAD_INPUT_BYTES];
    input[..SHARED_AT].copy_from_slice(PAD_DOMAIN);
    input[SHARED_AT..SESSION_AT].copy_from_slice(shared);
    input[SESSION_AT..SLOT_AT].copy_from_slice(session);
    input[SLOT_AT..HALF_AT].copy_from_slice(&slot.to_le_bytes());
    let mut wide = [0u8; 64];
    for (half, out) in wide.as_chunks_mut::<32>().0.iter_mut().enumerate() {
        input[HALF_AT] = half as u8;
        out.copy_from_slice(&hash(&input));
    }
    Scalar::from_bytes_mod_order_wide(&wide)
}

/// A member's mask for `slot`: its pads with every peer, added or subtracted.
pub fn mask(
    hash: &impl Fn(&[u8]) -> [u8; 32],
    session: &[u8; 32],
    slot: u32,
    peers: &[Peer],
) -> Scalar {
    peers.iter().fold(Scalar::ZERO, |acc, peer| {
        let peer_pad = pad(hash, &peer.shared, session, slot);
        if peer.adds {
            acc + peer_pad
        } else {
            acc - peer_pad
        }
    })
}

/// `message`, `message²`, ..., `messageⁿ`.
pub fn powers(message: Scalar, n: usize) -> impl Iterator<Item = Scalar> {
    core::iter::successors(Some(message), move |power| Some(power * message)).take(n)
}

/// What a member posts to send `message` among `n` members: slot `k` (from 1) holds
/// `message^k` plus the member's mask for slot `k`.
pub fn contribution(
    hash: &impl Fn(&[u8]) -> [u8; 32],
    session: &[u8; 32],
    message: Scalar,
    n: usize,
    peers: &[Peer],
) -> Vec<Scalar> {
    powers(message, n)
        .zip(1u32..)
        .map(|(power, slot)| power + mask(hash, session, slot, peers))
        .collect()
}

/// Whether `posted` is a [`contribution`] of `message`, made with these `peers`: what a member's
/// post must be, checked once it has revealed its secrets.
pub fn is_contribution(
    hash: &impl Fn(&[u8]) -> [u8; 32],
    session: &[u8; 32],
    message: Scalar,
    posted: &[Scalar],
    peers: &[Peer],
) -> bool {
    powers(message, posted.len())
        .zip(posted)
        .zip(1u32..)
        .all(|((power, value), slot)| *value - mask(hash, session, slot, peers) == power)
}

/// Whether `messages` have the power sums `sums`: `sums[k - 1]` is the sum of their `k`-th
/// powers, for every `k` from 1 to `sums.len()`.
///
/// With as many sums as messages, at most one set of messages passes (in a field whose
/// characteristic exceeds their number, as a scalar field's does), so this checks a solution
/// without finding one.
pub fn sums_match(messages: &[Scalar], sums: &[Scalar]) -> bool {
    let mut running: Vec<Scalar> = messages.to_vec();
    for sum in sums {
        if running.iter().sum::<Scalar>() != *sum {
            return false;
        }
        for (power, message) in running.iter_mut().zip(messages) {
            *power *= message;
        }
    }
    true
}

/// `scalar` in [`LIMBS`] limbs of [`LIMB_BITS`] bits each, lowest first. The top limb holds
/// what is left of the scalar's 253 bits.
pub fn split(scalar: &Scalar) -> [u128; LIMBS] {
    let bytes = scalar.to_bytes();
    let mut limbs = [0u128; LIMBS];
    for (limb, chunk) in limbs.iter_mut().zip(bytes.chunks((LIMB_BITS / 8) as usize)) {
        let mut wide = [0u8; 16];
        wide[..chunk.len()].copy_from_slice(chunk);
        *limb = u128::from_le_bytes(wide);
    }
    limbs
}

/// The scalar whose limbs, added up across members, are `limbs`: `limbs[0] + limbs[1]·2⁹⁶ +
/// limbs[2]·2¹⁹²`, modulo the group order.
pub fn join(limbs: [u128; LIMBS]) -> Scalar {
    let base = Scalar::from(1u128 << LIMB_BITS);
    limbs
        .iter()
        .rev()
        .fold(Scalar::ZERO, |acc, limb| acc * base + Scalar::from(*limb))
}

/// The distinct messages whose power sums are `sums`, sorted by their encoding; `None` if there
/// are none.
///
/// A client's work, not a contract's. Newton's identities turn the power sums into the
/// coefficients of the polynomial whose roots are the messages, and Cantor–Zassenhaus
/// splitting finds the roots. A jammed round's sums make a random polynomial, which seldom splits
/// into distinct linear factors; this sees that and returns `None`. About one time in `n!` it does
/// split, and this returns messages nobody sent.
pub fn solve(sums: &[Scalar]) -> Option<Vec<Scalar>> {
    let n = sums.len();
    if n == 0 {
        return Some(Vec::new());
    }

    // Newton's identities: k·e_k = Σ_{i=1..k} (−1)^(i−1) e_(k−i) p_i, with e_0 = 1.
    let mut e = vec![Scalar::ONE];
    for k in 1..=n {
        let mut acc = Scalar::ZERO;
        for i in 1..=k {
            let term = e[k - i] * sums[i - 1];
            if i.is_multiple_of(2) {
                acc -= term;
            } else {
                acc += term;
            }
        }
        e.push(acc * Scalar::from(k as u64).invert());
    }

    // (z − m_1)···(z − m_n) = Σ_k (−1)^k e_k z^(n−k). Coefficients are lowest first.
    let f: Poly = (0..=n)
        .map(|i| {
            let k = n - i;
            if k.is_multiple_of(2) { e[k] } else { -e[k] }
        })
        .collect();

    // The messages are distinct roots exactly when f divides z^ℓ − z.
    let order = group_order();
    let mut frobenius = pow_mod(&[Scalar::ZERO, Scalar::ONE], &order, &f);
    frobenius.resize(2.max(frobenius.len()), Scalar::ZERO);
    frobenius[1] -= Scalar::ONE;
    if !div_rem(&trim(frobenius), &f).1.is_empty() {
        return None;
    }

    let mut roots = Vec::with_capacity(n);
    split_roots(f, &mut roots)?;
    roots.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    (roots.len() == n).then_some(roots)
}

// How many values of `a` Cantor–Zassenhaus tries before it gives up on splitting a polynomial.
// Each splits a product of distinct linear factors with probability at least a half.
const SPLIT_ATTEMPTS: u64 = 256;

// A polynomial, lowest coefficient first, with no zero leading coefficient (the zero polynomial is
// empty).
type Poly = Vec<Scalar>;

// Drop zero leading coefficients.
fn trim(mut p: Poly) -> Poly {
    while p.last() == Some(&Scalar::ZERO) {
        p.pop();
    }
    p
}

// Scale so that the leading coefficient is one.
fn monic(p: Poly) -> Poly {
    let inv = p.last().map_or(Scalar::ONE, Scalar::invert);
    p.into_iter().map(|c| c * inv).collect()
}

// Quotient and remainder of `a` by a nonzero `b`.
fn div_rem(a: &[Scalar], b: &[Scalar]) -> (Poly, Poly) {
    let degree_b = b.len() - 1;
    let mut r = a.to_vec();
    if r.len() <= degree_b {
        return (Vec::new(), trim(r));
    }
    let inv = b[degree_b].invert();
    let mut q = vec![Scalar::ZERO; r.len() - degree_b];
    for i in (0..q.len()).rev() {
        let c = r[i + degree_b] * inv;
        q[i] = c;
        for (j, bj) in b.iter().enumerate() {
            r[i + j] -= c * bj;
        }
    }
    r.truncate(degree_b);
    (trim(q), trim(r))
}

fn mul_mod(a: &[Scalar], b: &[Scalar], m: &[Scalar]) -> Poly {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut p = vec![Scalar::ZERO; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            p[i + j] += x * y;
        }
    }
    div_rem(&trim(p), m).1
}

// `base^exp` modulo `m`, for an exponent of 32 little-endian bytes.
fn pow_mod(base: &[Scalar], exp: &[u8; 32], m: &[Scalar]) -> Poly {
    let mut acc = div_rem(&[Scalar::ONE], m).1;
    for byte in exp.iter().rev() {
        for bit in (0..8).rev() {
            acc = mul_mod(&acc, &acc, m);
            if (byte >> bit) & 1 == 1 {
                acc = mul_mod(&acc, base, m);
            }
        }
    }
    acc
}

// The monic greatest common divisor of `a` and `b`, by Euclid's algorithm.
fn gcd(mut a: Poly, mut b: Poly) -> Poly {
    while !b.is_empty() {
        let r = div_rem(&a, &b).1;
        a = b;
        b = r;
    }
    monic(a)
}

// ℓ, the group order, as 32 little-endian bytes: ℓ − 1 is the scalar −1.
fn group_order() -> [u8; 32] {
    let mut order = (-Scalar::ONE).to_bytes();
    for byte in order.iter_mut() {
        let (sum, carry) = byte.overflowing_add(1);
        *byte = sum;
        if !carry {
            break;
        }
    }
    order
}

// (ℓ − 1)/2, as 32 little-endian bytes: the scalar −1, halved.
fn half_order() -> [u8; 32] {
    let mut half = (-Scalar::ONE).to_bytes();
    let mut carry = 0;
    for byte in half.iter_mut().rev() {
        let next = *byte & 1;
        *byte = (*byte >> 1) | (carry << 7);
        carry = next;
    }
    half
}

// Cantor–Zassenhaus: for a monic `g` with distinct roots, all in the field, push its roots. For
// each `a`, half of the roots `r` have `r + a` a square, and so are roots of
// `(z + a)^((ℓ−1)/2) − 1`; the gcd with that splits `g`, unless every root fell on one side.
fn split_roots(g: Poly, roots: &mut Vec<Scalar>) -> Option<()> {
    match g.len() {
        0 | 1 => return Some(()),
        2 => {
            roots.push(-g[0]);
            return Some(());
        }
        _ => {}
    }
    let half = half_order();
    for a in 0..SPLIT_ATTEMPTS {
        let mut h = pow_mod(&[Scalar::from(a), Scalar::ONE], &half, &g);
        if h.is_empty() {
            h.push(Scalar::ZERO);
        }
        h[0] -= Scalar::ONE;
        let d = gcd(g.clone(), trim(h));
        if d.len() > 1 && d.len() < g.len() {
            let rest = monic(div_rem(&g, &d).0);
            split_roots(d, roots)?;
            return split_roots(rest, roots);
        }
    }
    None
}
