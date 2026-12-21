//! The client's half: a passkey that signs, the challenge it signs, and the assertion a browser
//! would return.
//!
//! The account only verifies, so signing is here, built on the crate's own arithmetic. The
//! arithmetic is checked against outside signatures in `tests/p256.rs`, and the whole check
//! against a real browser's assertion in `tests/chromium.rs`.

#![allow(dead_code)]

use passkey::p256::{self, Limbs, N};
use passkey::webauthn::base64url;
use passkey::*;
use sha2::{Digest, Sha256};
use thruput_sdk::call::RawCallError;
use thruput_sdk::types::transaction::Uniquifier;
use thruput_sdk::*;
use thruput_signed_op_if::Operation;

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// A passkey: a P-256 secret key. Deterministic, for tests only.
pub struct Signer {
    secret: Limbs,
}

impl Signer {
    /// The key whose secret is `sha256(seed)`, reduced below `n`.
    pub fn new(seed: &[u8]) -> Self {
        Self {
            secret: below_n(sha256(seed)),
        }
    }

    pub fn public_key(&self) -> P256PublicKey {
        let point = p256::double_mul(&self.secret, &[0; 8], &p256::generator())
            .to_affine()
            .unwrap();
        P256PublicKey {
            x: p256::bytes(&p256::P.from_montgomery(&point.x)),
            y: p256::bytes(&p256::P.from_montgomery(&point.y)),
        }
    }

    /// ECDSA: with a nonce `k`, `r` is `(k·G).x mod n` and `s` is `k⁻¹(e + r·d) mod n`. The nonce
    /// is derived from the key and the digest, so a signature is reproducible.
    pub fn sign(&self, digest: &[u8; 32]) -> P256Signature {
        let mut seed = p256::bytes(&self.secret).to_vec();
        seed.extend_from_slice(digest);
        let k = below_n(sha256(&seed));

        let point = p256::double_mul(&k, &[0; 8], &p256::generator())
            .to_affine()
            .unwrap();
        let r = below_n(p256::bytes(&p256::P.from_montgomery(&point.x)));

        let kept = |v: &Limbs| N.to_montgomery(v);
        let e = kept(&below_n(*digest));
        let sum = N.add(&e, &N.mul(&kept(&r), &kept(&self.secret)));
        let s = N.from_montgomery(&N.mul(&N.invert(&kept(&k)), &sum));
        P256Signature {
            r: p256::bytes(&r),
            s: p256::bytes(&s),
        }
    }
}

/// A 32-byte big-endian number, reduced below `n` (it is below `2n`).
fn below_n(bytes: [u8; 32]) -> Limbs {
    let value = p256::limbs(&bytes);
    if p256::less(&value, &N.modulus) {
        value
    } else {
        N.sub(&value, &N.modulus)
    }
}

/// The relying party and origin the tests' accounts trust.
pub const RP_ID: &str = "wallet.example";
pub const ORIGIN: &str = "https://wallet.example";

/// An operation the passkey signs, as the wire carries it.
pub fn operation(request: &Request, block_expiry_height: i64, nonce: u64) -> Operation<Request> {
    Operation {
        block_expiry_height: BlockHeight::from_blocks(block_expiry_height),
        nonce,
        body: Encoded::new(request).expect("encoding the request"),
    }
}

/// Another copy of `op`, to submit twice.
pub fn copy(op: &Operation<Request>) -> Operation<Request> {
    let request = op.body.decode().expect("decoding the request");
    operation(&request, op.block_expiry_height.as_blocks(), op.nonce)
}

/// What the passkey signs for `op` at `account`: computed here as a client would, from the
/// standard signed-operation preimage.
pub fn challenge(account: ContractAddress, op: &Operation<Request>) -> [u8; 32] {
    challenge_on(thruput_sdk::test_network_hash(), account, op)
}

/// [`challenge`], on the network whose hash is `network`.
pub fn challenge_on(
    network: NetworkHash,
    account: ContractAddress,
    op: &Operation<Request>,
) -> [u8; 32] {
    let request = op.body.decode().expect("decoding the request");
    let preimage = thruput_domain_separator::SignedOp {
        network,
        verifying_contract: account,
        uniquifier: Uniquifier {
            block_expiry_height: op.block_expiry_height,
            nonce: op.nonce,
        },
        body: &request,
    }
    .preimage()
    .expect("encoding the preimage");
    sha256(&preimage)
}

/// A WebAuthn assertion, as a browser returns it, with the signature unwrapped from DER.
#[derive(Clone)]
pub struct Assertion {
    pub authenticator_data: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub signature: P256Signature,
}

/// How the browser and authenticator behave when making an assertion. The default is a passkey
/// on `wallet.example`, asked by `https://wallet.example`, that verified the person.
#[derive(Clone)]
pub struct Browser {
    pub rp_id: String,
    pub origin: String,
    pub flags: u8,
    pub cross_origin: bool,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            rp_id: RP_ID.into(),
            origin: ORIGIN.into(),
            // User present and user verified.
            flags: 0x05,
            cross_origin: false,
        }
    }
}

impl Browser {
    /// The assertion `signer` makes of `challenge`, through this browser.
    pub fn assert(&self, signer: &Signer, challenge: &[u8; 32]) -> Assertion {
        let mut authenticator_data = sha256(self.rp_id.as_bytes()).to_vec();
        authenticator_data.push(self.flags);
        // A synced passkey's signature counter is always zero.
        authenticator_data.extend_from_slice(&[0; 4]);

        let challenge = String::from_utf8(base64url(challenge).to_vec()).unwrap();
        let client_data_json = format!(
            r#"{{"type":"webauthn.get","challenge":"{challenge}","origin":"{}","crossOrigin":{}}}"#,
            self.origin, self.cross_origin
        )
        .into_bytes();

        let mut signed = authenticator_data.clone();
        signed.extend_from_slice(&sha256(&client_data_json));
        Assertion {
            signature: signer.sign(&sha256(&signed)),
            authenticator_data,
            client_data_json,
        }
    }
}

/// The call was refused with `expected`.
pub fn refused<E: core::fmt::Debug + PartialEq + thruput_sdk::exn::Exn + ReadXDROwned>(
    result: &TransactResult,
    expected: E,
) {
    result.assert_abort();
    match into_root_call_result::<()>(result) {
        Err(RawCallError::Exception(error)) => assert_eq!(error.try_as::<E>(), Some(expected)),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}
