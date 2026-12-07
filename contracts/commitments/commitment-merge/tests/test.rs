mod common;

#[test]
fn native_merge() {
    common::exercise(false);
}

// Changing only the nonce point must change the challenge, even if the prover
// and verifier both use the same challenge helper.
#[test]
fn challenge_binds_nonce_point() {
    use commitment_merge::{LEFT, RIGHT, challenge};
    use sha2::{Digest, Sha256};
    use thruput_sdk::*;
    let for_nonce = |nonce| {
        challenge(
            |bytes| Sha256::digest(bytes).into(),
            NetworkHash::new(SHA256Hash::new([31; 32])),
            ContractAddress::named("contract"),
            ContractAddress::named("owner"),
            SHA256Hash::new([1; 32]),
            nonce,
        )
    };
    assert_ne!(for_nonce(LEFT), for_nonce(RIGHT));
}
