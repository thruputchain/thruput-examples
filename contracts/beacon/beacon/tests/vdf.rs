//! The VDF on its own, outside any contract, against a reference.
//!
//! The expected values come from an independent implementation in Python's big integers: the
//! same hashes, `pow(x, 2**t, N)` for the output, `pow(x, 2**t // l, N)` for the proof, and 64
//! Miller–Rabin rounds on random bases for the prime.

use beacon::mont::{self, Modulus};
use beacon::vdf::*;
use thruput_sdk::crypto::SHA256Hash;

fn seed() -> SHA256Hash {
    SHA256Hash::from([0x42; 32])
}

fn hex(hash: &SHA256Hash) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_of(a: &Residue) -> String {
    hex(&sha256(&[&to_bytes(a)]))
}

#[test]
fn rsa_2048_is_the_challenge_number() {
    // The leading and trailing digits of RSA-2048, as the RSA Factoring Challenge printed it.
    let n = RSA.n();
    assert_eq!(n[LIMBS - 1], 0xc797_0cee);
    assert_eq!(n[0], 0x361c_c7e5);
    // 1, in Montgomery form, times itself is itself, and conversions undo each other.
    assert_eq!(RSA.mul(&RSA.one(), &RSA.one()), RSA.one());
    let mut seven = [0u32; LIMBS];
    seven[0] = 7;
    assert_eq!(RSA.from_montgomery(&RSA.to_montgomery(&seven)), seven);
}

#[test]
fn montgomery_products_match_u128() {
    // A 128-bit modulus, and factors small enough that their product fits a u128.
    let n: u128 = 0xa54c_6617_5d9d_c9f8_1818_e811_892f_902b;
    let modulus = Modulus::new(limbs(n)).unwrap();
    for (a, b) in [
        (3u128, 5u128),
        (u64::MAX as u128, 0x1234_5678),
        (n >> 64, n >> 66),
    ] {
        let product = modulus.from_montgomery(&modulus.mul(
            &modulus.to_montgomery(&limbs(a)),
            &modulus.to_montgomery(&limbs(b)),
        ));
        assert_eq!(product, limbs(a * b % n), "{a} · {b}");
    }
    // An even modulus, or one with its top bit clear, has no constants.
    assert!(Modulus::new(limbs(n - 1)).is_none());
    assert!(Modulus::new(limbs(n >> 1)).is_none());
}

fn limbs(n: u128) -> [u32; 4] {
    [
        n as u32,
        (n >> 32) as u32,
        (n >> 64) as u32,
        (n >> 96) as u32,
    ]
}

#[test]
fn primes_and_composites() {
    for p in [
        0xa54c_6617_5d9d_c9f8_1818_e811_892f_902b_u128,
        0xba20_e875_5de0_0997_84b5_a818_42d8_7209,
        0xb328_aa4a_03a5_6cc1_057a_40b2_2188_287f,
        0xb1b9_437c_e5a3_863e_1f52_5265_c8b0_07ef,
        0xbfa5_df15_04a6_5651_cdbd_e747_58d5_0f1b,
        0x932d_66a9_05c2_2d3f_64db_c8d3_0aaa_af81,
    ] {
        assert!(is_prime(p), "{p:#x} is prime");
    }
    // Composites with no factor below 256, and a product of two 64-bit primes.
    for c in [
        0x922f_f2f3_2643_3798_7e83_4904_fc17_3499_u128,
        0xafba_0189_10e8_ad01_86a7_4a63_a8c7_d9e1,
        0xa7c0_ef16_4dee_4812_b161_07f1_be43_7c7b,
        0x90c1_7a61_8629_2bb5_bf5b_411b_2449_1df7,
        0xa69d_8b55_21f2_67e2_5c0b_b40f_f3e6_ca73,
        0x95a6_423d_c030_1b21_5315_8ce4_0072_1f85,
        0xb900_024d_e0ae_cd7f_9cfa_966b_0eef_69e7,
    ] {
        assert!(!is_prime(c), "{c:#x} is composite");
    }
}

#[test]
fn a_proof_matches_the_reference() {
    let (y, pi) = prove(&seed(), 1000);
    let x = challenge(&seed());
    assert_eq!(
        hash_of(&RSA.from_montgomery(&x)),
        "600513ec9aa03adbede852ff9dd57d94c47912c13c981b1970ae9c735f60bc62"
    );
    let l = prime(&RSA.from_montgomery(&x), &y).unwrap();
    assert_eq!(l, 0x9913_e849_6689_5d24_f51d_7475_bbbf_1ef3);
    assert_eq!(
        two_pow_mod(1000, l),
        0x48bf_3600_4cbe_967f_f616_cc42_5e1c_2510
    );
    assert_eq!(
        hash_of(&pi),
        "f0cf40ecbddb5b527c0992c48364737afa785d00bd82cced3e9a01beac74d728"
    );
    assert_eq!(
        hex(&output(&y)),
        "57be356c23483375a2c5bb2cc63b886b862c1a3eb69b7c2dfc6fc577e82bd428"
    );
    assert!(verify(&x, 1000, &y, &pi));
}

#[test]
fn one_squaring_has_a_trivial_proof() {
    // 2^1 < ℓ, so the quotient is 0 and π is 1.
    let (y, pi) = prove(&seed(), 1);
    let mut one = [0u32; LIMBS];
    one[0] = 1;
    assert_eq!(pi, one);
    assert_eq!(
        hex(&output(&y)),
        "2f56b6e35c86c5602bc654067ed53c670c7e875f20d0ab48dd81e4373e05a984"
    );
    assert!(verify(&challenge(&seed()), 1, &y, &pi));
}

#[test]
fn either_sign_of_the_output_verifies_to_one_output() {
    let x = challenge(&seed());
    let (y, pi) = prove(&seed(), 200);
    let negated = mont::sub(RSA.n(), &y).0;
    assert!(verify(&x, 200, &negated, &pi));
    let negated_pi = mont::sub(RSA.n(), &pi).0;
    assert!(verify(&x, 200, &y, &negated_pi));
    assert_eq!(output(&negated), output(&y));
    assert_eq!(canonical(&negated), y);
}

#[test]
fn wrong_claims_fail() {
    let x = challenge(&seed());
    let (y, pi) = prove(&seed(), 300);
    assert!(verify(&x, 300, &y, &pi));

    let mut one = [0u32; LIMBS];
    one[0] = 1;
    let y_plus_one = mont::add(&y, &one).0;
    assert!(!verify(&x, 300, &y_plus_one, &pi), "another output");
    assert!(
        !verify(&x, 300, &y, &mont::add(&pi, &one).0),
        "another proof"
    );
    assert!(!verify(&x, 299, &y, &pi), "fewer squarings");
    assert!(!verify(&x, 301, &y, &pi), "more squarings");
    assert!(
        !verify(&challenge(&SHA256Hash::from([0x43; 32])), 300, &y, &pi),
        "another seed"
    );

    // The output one squaring short, with its own proof, is not the output.
    let (short, short_pi) = prove(&seed(), 299);
    assert!(!verify(&x, 300, &short, &short_pi));

    // Out of range: zero, N, and N + 1 (whose residue is 1).
    let zero = [0u32; LIMBS];
    assert!(!verify(&x, 300, &zero, &pi));
    assert!(!verify(&x, 300, &y, &zero));
    assert!(!verify(&x, 300, RSA.n(), &pi));
    assert!(!verify(&x, 300, &y, &mont::add(RSA.n(), &one).0));
}

#[test]
fn bytes_round_trip() {
    let (y, _) = prove(&seed(), 10);
    assert_eq!(from_bytes(&to_bytes(&y)), y);
    assert_eq!(to_bytes(RSA.n()), RSA_2048);
}
