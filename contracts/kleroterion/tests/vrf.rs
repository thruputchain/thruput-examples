//! The draw's cryptography: proofs from the independent prover in `common` check on the host, and
//! nothing else does; outputs are the prover's; and thresholds draw the panel on average.

mod common;

use common::*;
use curve25519_dalek::ristretto::CompressedRistretto;
use kleroterion::vrf::{self, BASEPOINT, Point, Proof};
use thruput_sdk::*;

fn owner() -> ContractAddress {
    ContractAddress::named("alice")
}

// A base point, hashed on the host as a round's is.
fn base(seed: &'static str) -> Point {
    in_call_frame(move || vrf::hash_to_point(&crypto::sha256(seed.as_bytes())).unwrap())
}

fn verify(owner: ContractAddress, key: Point, base: Point, proof: Proof) -> Option<[u8; 32]> {
    in_call_frame(move || vrf::verify(&owner, &key, &base, &proof).map(|output| *output))
}

#[test]
fn a_proof_checks_and_gives_the_jurors_output() {
    let alice = Secret::new("alice");
    let h = base("round");
    let proof = alice.prove(&owner(), &h);
    assert_eq!(proof.gamma, alice.gamma(&h));
    assert_eq!(verify(owner(), alice.key, h, proof), Some(alice.output(&h)));
}

// Each round has its own base, so a juror's output, and whether it draws them, changes from round
// to round.
#[test]
fn each_base_gives_its_own_output() {
    let alice = Secret::new("alice");
    let (first, second) = (base("round 0"), base("round 1"));
    assert_ne!(first, second);
    assert_ne!(alice.output(&first), alice.output(&second));
    assert_eq!(
        verify(owner(), alice.key, second, alice.prove(&owner(), &second)),
        Some(alice.output(&second))
    );
}

#[test]
fn only_the_proof_checks() {
    let alice = Secret::new("alice");
    let bob = Secret::new("bob");
    let h = base("round");
    let proof = alice.prove(&owner(), &h);

    // Sent by another account: the owner is in the challenge.
    assert_eq!(
        verify(ContractAddress::named("mallory"), alice.key, h, proof),
        None
    );
    // Under another key, or another base.
    assert_eq!(verify(owner(), bob.key, h, proof), None);
    assert_eq!(verify(owner(), alice.key, base("other"), proof), None);
    // With the output of another key: Bob's `Γ` for this base, which would draw differently.
    let swapped = Proof {
        gamma: bob.gamma(&h),
        ..proof
    };
    assert_eq!(verify(owner(), alice.key, h, swapped), None);
    // With a bit of the challenge or the response flipped.
    let mut challenge = proof;
    challenge.challenge[0] ^= 1;
    assert_eq!(verify(owner(), alice.key, h, challenge), None);
    let mut response = proof;
    response.response[0] ^= 1;
    assert_eq!(verify(owner(), alice.key, h, response), None);
}

// The response must be a canonical scalar, below the group's order: `s + ℓ` would give the same
// commitments, and the host refuses it.
#[test]
fn a_response_past_the_order_does_not_check() {
    let alice = Secret::new("alice");
    let h = base("round");
    let mut proof = alice.prove(&owner(), &h);
    // ℓ, little-endian.
    let order: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
        0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];
    let mut carry = 0u16;
    for (s, l) in proof.response.iter_mut().zip(order) {
        let sum = u16::from(*s) + u16::from(l) + carry;
        *s = sum as u8;
        carry = sum >> 8;
    }
    assert_eq!(carry, 0, "s + ℓ fits in 32 bytes");
    assert_eq!(verify(owner(), alice.key, h, proof), None);
}

// With the standard generator as the base, `Γ` is the key: a proof that the owner holds its
// secret, which joining asks for.
#[test]
fn a_proof_on_the_generator_shows_the_secret() {
    let alice = Secret::new("alice");
    let proof = alice.prove(&owner(), &BASEPOINT);
    assert_eq!(proof.gamma, alice.key);
    assert!(verify(owner(), alice.key, BASEPOINT, proof).is_some());
}

#[test]
fn a_hashed_base_is_a_point_and_depends_on_the_seed() {
    let (a, b) = (base("one"), base("two"));
    assert_ne!(a, b);
    assert_eq!(base("one"), a);
    for point in [a, b] {
        assert!(CompressedRistretto(point).decompress().is_some());
    }
}

#[test]
fn a_threshold_draws_the_panel_on_average() {
    assert_eq!(vrf::threshold(9, 9), u64::MAX);
    assert_eq!(vrf::threshold(9, 3), u64::MAX);
    assert_eq!(vrf::threshold(1, 2), 1 << 63);

    // 2,000 jurors and a panel of 100: the count is within five standard deviations, about 49, of
    // 100.
    let h = base("round");
    let threshold = vrf::threshold(100, 2_000);
    let drawn = (0..2_000)
        .filter(|i| Secret::new(&format!("juror-{i}")).is_drawn(&h, threshold))
        .count();
    assert!((51..=149).contains(&drawn), "{drawn} drawn");
}

#[test]
fn a_draw_is_the_first_eight_bytes_against_the_threshold() {
    let mut output = SHA256Hash::new([0xff; 32]);
    output[..8].copy_from_slice(&41u64.to_be_bytes());
    assert!(vrf::is_drawn(&output, 42));
    assert!(!vrf::is_drawn(&output, 41));
    assert!(!vrf::is_drawn(&SHA256Hash::new([0xff; 32]), u64::MAX));
}
