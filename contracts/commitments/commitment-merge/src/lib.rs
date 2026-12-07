#![cfg_attr(not(feature = "dev"), no_std)]

use curve25519_dalek::{constants::RISTRETTO_BASEPOINT_COMPRESSED, scalar::Scalar};
use thruput_sdk::{storage::Value, *};

thruput_sdk::declare_mock_contract!();

// Fixed input commitments. The test recreates them from the amounts 3 and 4 and their blindings.
pub const LEFT: SHA256Hash = SHA256Hash::new(hex_literal::hex!(
    "586b4980f02fd06e35581233423b7f68642ebdbeb63ac3d2fd9beb4bd27db234"
));
pub const RIGHT: SHA256Hash = SHA256Hash::new(hex_literal::hex!(
    "a8a46675eb36786a50d68c4fcbbeed54dbbd12ce12e9872a09203733431a852f"
));

#[contract_type]
#[derive(Clone, Debug)]
pub struct Proof {
    pub nonce_point: SHA256Hash,
    pub response: SHA256Hash,
}

// All fields have fixed widths. Both prover and verifier hash the same statement.
pub fn challenge(
    hash: impl FnOnce(&[u8]) -> [u8; 32],
    network: NetworkHash,
    contract: ContractAddress,
    owner: ContractAddress,
    output: SHA256Hash,
    nonce_point: SHA256Hash,
) -> Scalar {
    let label = b"thruput.example.merge.v1";
    let mut domain = [0; 32];
    domain[..label.len()].copy_from_slice(label);
    let statement = [
        domain,
        network.into_inner().into_inner(),
        contract.into_inner(),
        owner.into_inner(),
        LEFT.into_inner(),
        RIGHT.into_inner(),
        output.into_inner(),
        nonce_point.into_inner(),
    ];
    Scalar::from_bytes_mod_order(hash(statement.as_flattened()))
}

fn conserved(output: SHA256Hash, proof: &Proof) -> bool {
    if output == SHA256Hash::default() || proof.nonce_point == SHA256Hash::default() {
        return false;
    }
    let c = challenge(
        |data| crypto::sha256(data).into_inner(),
        block::get_network_hash(),
        get_current_address(),
        get_caller(),
        output,
        proof.nonce_point,
    );
    // sB - R - c·left - c·right + c·output = 0. The host validates canonical encodings.
    let mut packed = [[0u8; 64]; 5];
    for (term, (scalar, point)) in packed.iter_mut().zip([
        (
            proof.response.into_inner(),
            RISTRETTO_BASEPOINT_COMPRESSED.to_bytes(),
        ),
        ((-Scalar::ONE).to_bytes(), proof.nonce_point.into_inner()),
        ((-c).to_bytes(), LEFT.into_inner()),
        ((-c).to_bytes(), RIGHT.into_inner()),
        (c.to_bytes(), output.into_inner()),
    ]) {
        term[..32].copy_from_slice(&scalar);
        term[32..].copy_from_slice(&point);
    }
    match crypto::ristretto255_msm(packed.as_flattened()) {
        Err(error) if error.is_invalid_input() => false,
        result => {
            result
                .or_syscall_throw(sys::SyscallNo::kRistretto255Msm)
                .into_inner()
                == [0; 32]
        }
    }
}

#[contract_exception]
pub enum MergeError {
    AlreadyInitialized = 1,
    WrongOwner = 2,
    AlreadySpent = 3,
    InvalidProof = 4,
}

#[thruput_sdk::storage]
pub struct CommitmentMerge {
    owner: Value<ContractAddress>,
    merged: Value<SHA256Hash>,
}

#[contract(throws = MergeError)]
impl CommitmentMerge {
    /// Call in the deployment transaction. Each instance owns one pair.
    pub fn initialize(&mut self) {
        ensure(
            self.owner.try_get().none_if_missing().is_none(),
            MergeError::AlreadyInitialized,
        );
        self.owner.set_exclusive(&get_caller());
    }

    /// Zero means the pair is unspent. A successful merge records its sole output.
    pub fn output(&self) -> SHA256Hash {
        self.merged.try_get().none_if_missing().unwrap_or_default()
    }

    /// Add the two input commitments. The owner supplies no arguments.
    pub fn merge_direct(&mut self) {
        self.require_unspent_pair();
        let mut terms = [[0u8; 64]; 2];
        for (term, point) in terms.iter_mut().zip([LEFT, RIGHT]) {
            term[..32].copy_from_slice(Scalar::ONE.as_bytes());
            term[32..].copy_from_slice(&point.into_inner());
        }
        let sum = crypto::ristretto255_msm(terms.as_flattened())
            .or_syscall_throw(sys::SyscallNo::kRistretto255Msm);
        self.merged
            .set_exclusive(&SHA256Hash::new(sum.into_inner()));
    }

    /// Spend the pair with a holder-chosen output and its conservation proof.
    pub fn merge(&mut self, output: SHA256Hash, proof: Proof) {
        self.require_unspent_pair();
        ensure(
            output != LEFT && output != RIGHT && conserved(output, &proof),
            MergeError::InvalidProof,
        );
        self.merged.set_exclusive(&output);
    }
}

impl CommitmentMerge {
    fn require_unspent_pair(&self) {
        ensure(
            self.owner.try_get().none_if_missing() == Some(get_caller()),
            MergeError::WrongOwner,
        );
        ensure(
            self.output() == SHA256Hash::default(),
            MergeError::AlreadySpent,
        );
    }
}
