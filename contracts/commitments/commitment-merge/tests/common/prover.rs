use commitment_merge::{LEFT, Proof, RIGHT, challenge};
use curve25519_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT as B, ristretto::RistrettoPoint, scalar::Scalar,
};
use sha2::{Digest, Sha256, Sha512};
use thruput_sdk::*;

// The caller builds commitments and the proof off chain.
pub(super) fn commitment(value: u64, blind: Scalar) -> SHA256Hash {
    let h = RistrettoPoint::from_uniform_bytes(
        &Sha512::digest(b"thruput.example.merge.value-generator.v1").into(),
    );
    SHA256Hash::new((Scalar::from(value) * h + blind * B).compress().to_bytes())
}

fn random_scalar() -> Scalar {
    let mut wide = [0u8; 64];
    getrandom::fill(&mut wide).unwrap();
    Scalar::from_bytes_mod_order_wide(&wide)
}

pub(super) fn prove(
    value: u64,
    network: NetworkHash,
    contract: ContractAddress,
    owner: ContractAddress,
) -> (SHA256Hash, Proof) {
    let left_blind = Scalar::from(11u64);
    let right_blind = Scalar::from(17u64);
    assert_eq!(commitment(3, left_blind), LEFT);
    assert_eq!(commitment(4, right_blind), RIGHT);
    let output_blind = random_scalar();
    let output = commitment(value, output_blind);
    let nonce = random_scalar();
    let nonce_point = SHA256Hash::new((nonce * B).compress().to_bytes());
    let c = challenge(
        |data| Sha256::digest(data).into(),
        network,
        contract,
        owner,
        output,
        nonce_point,
    );
    let response = nonce + c * (left_blind + right_blind - output_blind);
    (
        output,
        Proof {
            nonce_point,
            response: SHA256Hash::new(response.to_bytes()),
        },
    )
}
