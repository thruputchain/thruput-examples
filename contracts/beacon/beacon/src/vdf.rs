//! A verifiable delay function: Wesolowski's, in the group of integers modulo RSA-2048.
//!
//! From a seed, [`challenge`] hashes an `x`. Its output is `y = x^(2^T) mod N`: `T` squarings,
//! one after another. Nobody knows a shortcut. Doing them in parallel does not help, since each
//! needs the last, and the shortcut through `x`'s order needs `N`'s factors, which nobody has.
//!
//! Checking `y` is quick. With it comes a proof `π = x^⌊2^T/ℓ⌋`, for a 128-bit prime `ℓ` hashed
//! from `x` and `y` ([`prime`]). Write `2^T = q·ℓ + r`; then `y = π^ℓ · x^r`, which takes two
//! 128-bit exponentiations, whatever `T` is ([`verify`]). A wrong `y` would need a `π` that is an
//! `ℓ`-th root, for an `ℓ` that is only known once `y` is fixed: Wesolowski's adaptive root
//! assumption is that nobody can find one.
//!
//! Every number is used up to sign. `-1` is the one element whose order everyone knows, so a
//! proof for `y` is a proof for `-y` too. [`canonical`] picks the smaller of `y` and `N - y`, and
//! the output is a hash of that ([`output`]). That is Wesolowski's construction in the group of
//! signed quadratic residues, which is how it is used with an RSA modulus. `x` is a square, so it
//! is in that group.
//!
//! The functions behind [`prove`] compute an output and its proof. They run on the host only,
//! and take `2·T` multiplications.

use crate::mont::{self, Modulus};
use thruput_sdk::crypto::SHA256Hash;

/// 32-bit limbs in a number modulo RSA-2048.
pub const LIMBS: usize = 64;

/// Bytes in a number modulo RSA-2048, big-endian.
pub const BYTES: usize = 4 * LIMBS;

/// RSA-2048 of the RSA Factoring Challenge, big-endian. RSA Laboratories published it in 2001, and
/// says no record of its two primes was kept; nobody has factored it since. Anyone who did could
/// skip the squarings, so the beacon's delay rests on this not happening.
pub const RSA_2048: [u8; BYTES] = [
    0xc7, 0x97, 0x0c, 0xee, 0xdc, 0xc3, 0xb0, 0x75, 0x44, 0x90, 0x20, 0x1a, 0x7a, 0xa6, 0x13, 0xcd,
    0x73, 0x91, 0x10, 0x81, 0xc7, 0x90, 0xf5, 0xf1, 0xa8, 0x72, 0x6f, 0x46, 0x35, 0x50, 0xbb, 0x5b,
    0x7f, 0xf0, 0xdb, 0x8e, 0x1e, 0xa1, 0x18, 0x9e, 0xc7, 0x2f, 0x93, 0xd1, 0x65, 0x00, 0x11, 0xbd,
    0x72, 0x1a, 0xee, 0xac, 0xc2, 0xac, 0xde, 0x32, 0xa0, 0x41, 0x07, 0xf0, 0x64, 0x8c, 0x28, 0x13,
    0xa3, 0x1f, 0x5b, 0x0b, 0x77, 0x65, 0xff, 0x8b, 0x44, 0xb4, 0xb6, 0xff, 0xc9, 0x33, 0x84, 0xb6,
    0x46, 0xeb, 0x09, 0xc7, 0xcf, 0x5e, 0x85, 0x92, 0xd4, 0x0e, 0xa3, 0x3c, 0x80, 0x03, 0x9f, 0x35,
    0xb4, 0xf1, 0x4a, 0x04, 0xb5, 0x1f, 0x7b, 0xfd, 0x78, 0x1b, 0xe4, 0xd1, 0x67, 0x31, 0x64, 0xba,
    0x8e, 0xb9, 0x91, 0xc2, 0xc4, 0xd7, 0x30, 0xbb, 0xbe, 0x35, 0xf5, 0x92, 0xbd, 0xef, 0x52, 0x4a,
    0xf7, 0xe8, 0xda, 0xef, 0xd2, 0x6c, 0x66, 0xfc, 0x02, 0xc4, 0x79, 0xaf, 0x89, 0xd6, 0x4d, 0x37,
    0x3f, 0x44, 0x27, 0x09, 0x43, 0x9d, 0xe6, 0x6c, 0xeb, 0x95, 0x5f, 0x3e, 0xa3, 0x7d, 0x51, 0x59,
    0xf6, 0x13, 0x58, 0x09, 0xf8, 0x53, 0x34, 0xb5, 0xcb, 0x18, 0x13, 0xad, 0xdc, 0x80, 0xcd, 0x05,
    0x60, 0x9f, 0x10, 0xac, 0x6a, 0x95, 0xad, 0x65, 0x87, 0x2c, 0x90, 0x95, 0x25, 0xbd, 0xad, 0x32,
    0xbc, 0x72, 0x95, 0x92, 0x64, 0x29, 0x20, 0xf2, 0x4c, 0x61, 0xdc, 0x5b, 0x3c, 0x3b, 0x79, 0x23,
    0xe5, 0x6b, 0x16, 0xa4, 0xd9, 0xd3, 0x73, 0xd8, 0x72, 0x1f, 0x24, 0xa3, 0xfc, 0x0f, 0x1b, 0x31,
    0x31, 0xf5, 0x56, 0x15, 0x17, 0x28, 0x66, 0xbc, 0xcc, 0x30, 0xf9, 0x50, 0x54, 0xc8, 0x24, 0xe7,
    0x33, 0xa5, 0xeb, 0x68, 0x17, 0xf7, 0xbc, 0x16, 0x39, 0x9d, 0x48, 0xc6, 0x36, 0x1c, 0xc7, 0xe5,
];

/// A number modulo RSA-2048, as limbs.
pub type Residue = [u32; LIMBS];

/// RSA-2048 and its Montgomery constants, worked out when the contract compiles.
pub const RSA: Modulus<LIMBS> = match Modulus::new(mont::from_be_bytes(&RSA_2048)) {
    Some(modulus) => modulus,
    None => panic!("RSA-2048 is odd and its top bit is set"),
};

/// Tags the hashes that make a challenge from a seed.
pub const CHALLENGE_DOMAIN: &[u8] = b"thruput-examples/beacon/challenge";

/// Tags the hash a proof's prime is found from.
pub const PRIME_DOMAIN: &[u8] = b"thruput-examples/beacon/prime";

/// Tags the hash of an output.
pub const OUTPUT_DOMAIN: &[u8] = b"thruput-examples/beacon/output";

/// How many odd numbers [`prime`] tries, from where the hash lands, before giving up. About one
/// odd number in 44 of this size is prime, so a run of 4,096 with none has probability below
/// `2^-130`.
pub const PRIME_TRIES: u32 = 4096;

/// The `x` for `seed`, in Montgomery form: the square of a number hashed from it.
///
/// The hash is eight SHA-256 blocks of [`CHALLENGE_DOMAIN`], the seed and a counter, 256 bytes,
/// reduced modulo `N`. Squaring puts `x` among the quadratic residues.
pub fn challenge(seed: &SHA256Hash) -> Residue {
    let mut bytes = [0u8; BYTES];
    for (i, block) in bytes.as_chunks_mut::<32>().0.iter_mut().enumerate() {
        *block = *sha256(&[CHALLENGE_DOMAIN, &**seed, &[i as u8]]);
    }
    let mut u: Residue = mont::from_be_bytes(&bytes);
    // `N > 2^2047`, so one subtraction reduces any 2048-bit number.
    if !mont::less(&u, RSA.n()) {
        u = mont::sub(&u, RSA.n()).0;
    }
    let u = RSA.to_montgomery(&u);
    RSA.mul(&u, &u)
}

/// `a` if it is the smaller of `a` and `N - a`, and `N - a` if that is.
pub fn canonical(a: &Residue) -> Residue {
    let negated = mont::sub(RSA.n(), a).0;
    if mont::less(&negated, a) { negated } else { *a }
}

/// Whether `a` is in `1..N`: a residue a proof may name.
pub fn in_range(a: &Residue) -> bool {
    !mont::is_zero(a) && mont::less(a, RSA.n())
}

/// The prime `ℓ` of the proof that `y` is `x`'s output, for `x` out of Montgomery form and `y`
/// canonical: the first prime from a number hashed from both, or `None` if [`PRIME_TRIES`] odd
/// numbers in a row are not.
///
/// The hash is SHA-256 of [`PRIME_DOMAIN`], `x` and `y`. Its first 16 bytes, with the top two bits
/// set to 1 and 0 and the bottom bit to 1, are the first number tried, so every number tried is
/// odd, between `2^127` and `2^127 + 2^126 + 2^13`.
pub fn prime(x: &Residue, y: &Residue) -> Option<u128> {
    let digest = sha256(&[PRIME_DOMAIN, &to_bytes(x), &to_bytes(y)]);
    let start = u128::from_be_bytes(digest[..16].try_into().expect("16 bytes"));
    let mut candidate = (start >> 2) | (1 << 127) | 1;
    for _ in 0..PRIME_TRIES {
        if is_prime(candidate) {
            return Some(candidate);
        }
        candidate += 2;
    }
    None
}

// The odd primes below 256: trial division by them turns away most candidates before
// Miller–Rabin.
const SMALL_PRIMES: [u32; 53] = [
    3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97,
    101, 103, 107, 109, 113, 127, 131, 137, 139, 149, 151, 157, 163, 167, 173, 179, 181, 191, 193,
    197, 199, 211, 223, 227, 229, 233, 239, 241, 251,
];

// Miller–Rabin's bases: the first 12 primes.
const BASES: [u32; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];

/// Whether `n`, an odd number above `2^127`, is prime: trial division by the primes below 256,
/// then a strong probable-prime test to each of the first 12 primes.
///
/// No 128-bit composite is known that passes all twelve, and the prover cannot pick `n`: it is
/// hashed from the output it claims.
pub fn is_prime(n: u128) -> bool {
    let limbs = [
        n as u32,
        (n >> 32) as u32,
        (n >> 64) as u32,
        (n >> 96) as u32,
    ];
    if SMALL_PRIMES.iter().any(|&p| remainder(&limbs, p) == 0) {
        return false;
    }
    let modulus = Modulus::new(limbs).expect("odd, and above 2^127");
    let n_minus_1 = n - 1;
    let twos = n_minus_1.trailing_zeros();
    let odd = n_minus_1 >> twos;
    // 1 and -1, in Montgomery form.
    let one = modulus.one();
    let minus_one = mont::sub(&limbs, &one).0;
    'bases: for base in BASES {
        let mut x = modulus.pow(&modulus.to_montgomery(&[base, 0, 0, 0]), odd);
        if x == one || x == minus_one {
            continue;
        }
        for _ in 1..twos {
            x = modulus.mul(&x, &x);
            if x == minus_one {
                continue 'bases;
            }
        }
        return false;
    }
    true
}

// `n mod p`, a limb at a time, in 64-bit arithmetic: a 128-bit remainder would need a host call
// in the guest.
fn remainder(limbs: &[u32; 4], p: u32) -> u32 {
    limbs
        .iter()
        .rev()
        .fold(0u64, |r, &limb| ((r << 32) | limb as u64) % p as u64) as u32
}

/// `2^t mod ℓ`, for `ℓ` from [`prime`].
pub fn two_to_the(t: u64, l: u128) -> u128 {
    let limbs = [
        l as u32,
        (l >> 32) as u32,
        (l >> 64) as u32,
        (l >> 96) as u32,
    ];
    let modulus = Modulus::new(limbs).expect("odd, and above 2^127");
    let two = modulus.to_montgomery(&[2, 0, 0, 0]);
    let r = modulus.from_montgomery(&modulus.pow(&two, t as u128));
    r.iter()
        .rev()
        .fold(0u128, |acc, &limb| (acc << 32) | limb as u128)
}

/// Whether `y` is the output, after `t` squarings, of the challenge `x` (in Montgomery form), with
/// `pi` its proof. `y` and `pi` must be in `1..N`, and either sign of `y` is accepted.
pub fn verify(x: &Residue, t: u64, y: &Residue, pi: &Residue) -> bool {
    if !in_range(y) || !in_range(pi) {
        return false;
    }
    let y = canonical(y);
    let Some(l) = prime(&RSA.from_montgomery(x), &y) else {
        return false;
    };
    let r = two_to_the(t, l);
    // π^ℓ · x^r, which is y if π is right.
    let claimed = RSA.from_montgomery(&RSA.pow2(&RSA.to_montgomery(pi), l, x, r));
    canonical(&claimed) == y
}

/// The beacon's output for the output `y`: SHA-256 of [`OUTPUT_DOMAIN`] and `y`, canonical.
pub fn output(y: &Residue) -> SHA256Hash {
    sha256(&[OUTPUT_DOMAIN, &to_bytes(&canonical(y))])
}

/// SHA-256 of `parts`, one after another. The contract hashes with the runtime's SHA-256. On the
/// host, the `sha2` crate computes the same hash, so these functions, and the prover, run outside
/// a transaction too.
pub fn sha256(parts: &[&[u8]]) -> SHA256Hash {
    #[cfg(target_arch = "riscv32")]
    {
        let mut hasher = thruput_sdk::Hasher::new();
        for part in parts {
            hasher.update(part);
        }
        hasher.finish()
    }
    #[cfg(not(target_arch = "riscv32"))]
    {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        for part in parts {
            hasher.update(part);
        }
        SHA256Hash::from(<[u8; 32]>::from(hasher.finalize()))
    }
}

/// The output of the challenge for `seed` after `t` squarings, canonical, and its proof.
///
/// This is the work the delay is made of: `t` squarings for the output, and `t` more steps for
/// the proof, each a squaring and perhaps a multiplication. On the host only.
#[cfg(not(target_arch = "riscv32"))]
pub fn prove(seed: &SHA256Hash, t: u64) -> (Residue, Residue) {
    let x = challenge(seed);
    let mut y = x;
    for _ in 0..t {
        y = RSA.mul(&y, &y);
    }
    let y = canonical(&RSA.from_montgomery(&y));
    let l = prime(&RSA.from_montgomery(&x), &y).expect("a prime among the tries");
    // π = x^⌊2^t/ℓ⌋, a bit of the quotient at a time, by long division: each step doubles the
    // remainder `r`, and the quotient's next bit is whether that reached ℓ.
    let mut pi = RSA.one();
    let mut r: u128 = 1;
    for _ in 0..t {
        pi = RSA.mul(&pi, &pi);
        // 2r ≥ ℓ, without computing 2r, which may not fit.
        if r >= l - r {
            r -= l - r;
            pi = RSA.mul(&pi, &x);
        } else {
            r *= 2;
        }
    }
    (y, RSA.from_montgomery(&pi))
}

/// `a`'s 256 big-endian bytes.
pub fn to_bytes(a: &Residue) -> [u8; BYTES] {
    let mut bytes = [0u8; BYTES];
    mont::to_be_bytes(a, &mut bytes);
    bytes
}

/// The residue whose 256 big-endian bytes are `bytes`. It may be `N` or more: see [`in_range`].
pub fn from_bytes(bytes: &[u8; BYTES]) -> Residue {
    mont::from_be_bytes(bytes)
}
