//! A juror's side of the draw, as a client off the chain computes it: the VRF prover, on
//! curve25519-dalek and the `sha2` crate, written apart from the contract's verifier, from the
//! layouts `kleroterion::vrf` documents.

#![allow(dead_code)]

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT;
use curve25519_dalek::ristretto::CompressedRistretto;
use curve25519_dalek::scalar::Scalar;
use kleroterion::Party;
use kleroterion::vrf::{CHALLENGE_DOMAIN, OUTPUT_DOMAIN, Point, Proof};
use sha2::{Digest, Sha256, Sha512};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

/// A juror's secret scalar, and the key it gives.
pub struct Secret {
    x: Scalar,
    pub key: Point,
}

impl Secret {
    /// A secret hashed from `name`, so each test juror has their own.
    pub fn new(name: &str) -> Self {
        let wide: [u8; 64] = Sha512::digest(format!("juror/{name}")).into();
        let x = Scalar::from_bytes_mod_order_wide(&wide);
        let key = (x * RISTRETTO_BASEPOINT_POINT).compress().to_bytes();
        Self { x, key }
    }

    /// `x·H` for the base `H`.
    pub fn gamma(&self, base: &Point) -> Point {
        let base = CompressedRistretto(*base).decompress().expect("a point");
        (self.x * base).compress().to_bytes()
    }

    /// The juror's output for `base`, which only they can compute.
    pub fn output(&self, base: &Point) -> [u8; 32] {
        output_of(&self.gamma(base))
    }

    /// Whether `base` draws the juror at `threshold`.
    pub fn is_drawn(&self, base: &Point, threshold: u64) -> bool {
        let output = self.output(base);
        u64::from_be_bytes(output[..8].try_into().unwrap()) < threshold
    }

    /// A proof, by the juror whose account is `owner`, of their output for `base`. With the
    /// standard generator as the base, it proves the juror holds the key's secret.
    pub fn prove(&self, owner: &ContractAddress, base: &Point) -> Proof {
        let h = CompressedRistretto(*base).decompress().expect("a point");
        let gamma = (self.x * h).compress().to_bytes();
        // A nonce hashed from the secret and what is proved, as Ed25519 makes one.
        let mut hasher = Sha512::new();
        hasher.update(self.x.as_bytes());
        hasher.update(owner.as_ref());
        hasher.update(base);
        let k = Scalar::from_bytes_mod_order_wide(&hasher.finalize().into());
        let u = (k * RISTRETTO_BASEPOINT_POINT).compress().to_bytes();
        let v = (k * h).compress().to_bytes();

        let mut hasher = Sha256::new();
        hasher.update(CHALLENGE_DOMAIN);
        for field in [owner.as_ref(), &self.key, base, &gamma, &u, &v] {
            hasher.update(field);
        }
        let digest = hasher.finalize();
        let mut challenge = [0u8; 16];
        challenge.copy_from_slice(&digest[..16]);
        let mut wide = [0u8; 32];
        wide[..16].copy_from_slice(&challenge);
        let c = Scalar::from_bytes_mod_order(wide);
        Proof {
            gamma,
            challenge,
            response: (k - c * self.x).to_bytes(),
        }
    }
}

/// The output of `gamma`: the SHA-256 of the output domain and `gamma`.
pub fn output_of(gamma: &Point) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(OUTPUT_DOMAIN);
    hasher.update(gamma);
    hasher.finalize().into()
}

/// The point `vrf::hash_to_point` hashes from `seed`, found off the chain, and the tries it took:
/// the first `SHA-256(seed ‖ i)`, with its top and bottom bits cleared, that is a point.
pub fn hash_to_point_off_chain(seed: &SHA256Hash) -> (Point, u32) {
    (0..=u8::MAX)
        .find_map(|counter| {
            let mut hasher = Sha256::new();
            hasher.update(**seed);
            hasher.update([counter]);
            let mut candidate: [u8; 32] = hasher.finalize().into();
            candidate[0] &= 0xfe;
            candidate[31] &= 0x7f;
            let tries = u32::from(counter) + 1;
            CompressedRistretto(candidate)
                .decompress()
                .map(|_| (candidate, tries))
        })
        .expect("256 hashes hold a point")
}

/// The SHA-256 of `domain` and then each of `fields`, as the contract hashes its ids and
/// commitments.
pub fn tagged(domain: &[u8], fields: &[&[u8]]) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    for field in fields {
        hasher.update(field);
    }
    SHA256Hash::new(hasher.finalize().into())
}

/// A salt hashed from `name`.
pub fn salt_from(name: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(format!("salt/{name}")).into())
}

/// The account a party's calls come from, in these tests.
pub fn party_name(party: Party) -> &'static str {
    match party {
        Party::Buyer => "buyer",
        Party::Seller => "seller",
    }
}

/// A party's share of the seed, in these tests.
pub fn seed_salt(party: Party) -> SHA256Hash {
    salt_from(&format!("{}/seed", party_name(party)))
}

/// The salt `juror`'s ballot in `round` hides its vote with, in these tests.
pub fn ballot_salt(juror: &str, round: u32) -> SHA256Hash {
    salt_from(&format!("{juror}/ballot/{round}"))
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/// Run `f` in a call frame, where the host answers SHA-256 and the Ristretto255 sums, and return
/// what it returns.
pub fn within<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    let env = TestEnvironment::no_cost();
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("tester"))
            .run(AssertUnwindSafe(move || {
                *sink.lock().unwrap() = Some(f());
            }))
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}
