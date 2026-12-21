//! A WebAuthn assertion: what a passkey signs, and the checks that make its signature mean "the
//! person approved this operation, on this site".
//!
//! A passkey does not sign the challenge it is given. The browser puts the challenge in a short
//! JSON object, the client data, and the authenticator signs its own data followed by the hash of
//! that object:
//!
//! ```text
//! signed            = authenticatorData || sha256(clientDataJSON)
//! authenticatorData = sha256(rpId) (32) || flags (1) || signCount (4) || extensions
//! clientDataJSON    = {"type":"webauthn.get","challenge":"<base64url>","origin":"<origin>",...}
//! ```
//!
//! [`check`] checks each part:
//!
//! - **The site.** An authenticator keeps a passkey for one relying party, a domain, and only
//!   signs for pages of that domain, so the first 32 bytes, `sha256(rpId)`, must be the account's.
//!   The client data's `origin`, the exact page that asked, must be the account's one origin.
//! - **The person.** The flags must say that a person was present and verified: Face ID, a
//!   fingerprint or a PIN, not just a tap.
//! - **The operation.** The challenge must be the one the account computes from the operation.
//! - **The signature**, over all of it, under the account's key.
//!
//! The cheap checks come first, so a malformed assertion costs its submitter little.
//!
//! # Reading the client data
//!
//! The client data is JSON, but it is not parsed here. WebAuthn fixes how browsers serialize its
//! first members -- `type`, then `challenge`, then `origin`, each as a JSON string, with nothing
//! between them -- so [`check`] compares the start of it byte for byte with what it must be, and
//! reads the origin up to its closing quote. Whatever follows (`crossOrigin`, `topOrigin`, and
//! members a browser may add) is not read, except that a page embedded in another site's frame,
//! `"crossOrigin":true`, is refused.
//!
//! The signature counter is not checked: a passkey synced between devices always reports zero.

use crate::p256;
use thruput_sdk::contract_exception;
use thruput_sdk::crypto::sha256;

/// The shortest authenticator data: the relying party's hash, the flags and the counter.
pub const MIN_AUTHENTICATOR_DATA_LEN: usize = 37;

/// The longest authenticator data accepted. Extensions make it longer than the minimum, but no
/// assertion an account needs comes near this.
pub const MAX_AUTHENTICATOR_DATA_LEN: usize = 256;

/// The longest client data accepted. Browsers send about 150 to 250 bytes.
pub const MAX_CLIENT_DATA_JSON_LEN: usize = 1024;

/// The flag a person's presence sets: a touch.
const USER_PRESENT: u8 = 1 << 0;

/// The flag a person's verification sets: biometrics or a PIN.
const USER_VERIFIED: u8 = 1 << 2;

/// How the client data starts: its type, then the opening of the challenge.
const TYPE_AND_CHALLENGE: &[u8] = br#"{"type":"webauthn.get","challenge":""#;

/// What comes between the challenge and the origin.
const BEFORE_ORIGIN: &[u8] = br#"","origin":""#;

/// What follows the origin when the page asking is framed by another site.
const CROSS_ORIGIN_TRUE: &[u8] = br#","crossOrigin":true"#;

/// Why an assertion was refused.
#[contract_exception]
pub enum AssertionError {
    /// The authenticator data or the client data is shorter or longer than an assertion's can be.
    Malformed = 1,
    /// The passkey belongs to another relying party.
    WrongRelyingParty = 2,
    /// The authenticator did not verify the person: no biometric or PIN.
    NotUserVerified = 3,
    /// The client data is not an assertion of this challenge.
    WrongChallenge = 4,
    /// The page that asked is not the account's origin.
    WrongOrigin = 5,
    /// The page that asked was framed by another site.
    CrossOrigin = 6,
    /// The signature does not verify under the passkey.
    InvalidSignature = 7,
}

/// What an assertion must match.
pub struct Expected<'a> {
    /// The account's passkey.
    pub key: &'a p256::Affine,
    /// `sha256` of the relying party's ID, a domain.
    pub rp_id_hash: &'a [u8; 32],
    /// `sha256` of the one origin allowed to ask.
    pub origin_hash: &'a [u8; 32],
    /// What the passkey must have signed.
    pub challenge: &'a [u8; 32],
}

/// Check an assertion: the authenticator's data, the browser's client data, and the signature
/// `(r, s)` over both. See the [module docs](self).
pub fn check(
    expected: &Expected,
    authenticator_data: &[u8],
    client_data_json: &[u8],
    r: &[u8; 32],
    s: &[u8; 32],
) -> Result<(), AssertionError> {
    if !(MIN_AUTHENTICATOR_DATA_LEN..=MAX_AUTHENTICATOR_DATA_LEN)
        .contains(&authenticator_data.len())
        || client_data_json.len() > MAX_CLIENT_DATA_JSON_LEN
    {
        return Err(AssertionError::Malformed);
    }

    if authenticator_data[..32] != expected.rp_id_hash[..] {
        return Err(AssertionError::WrongRelyingParty);
    }
    let required = USER_PRESENT | USER_VERIFIED;
    if authenticator_data[32] & required != required {
        return Err(AssertionError::NotUserVerified);
    }

    check_client_data(client_data_json, expected.challenge, expected.origin_hash)?;

    // The authenticator data and the client data's hash, in one buffer for the hash call.
    let mut signed = [0u8; MAX_AUTHENTICATOR_DATA_LEN + 32];
    let length = authenticator_data.len();
    signed[..length].copy_from_slice(authenticator_data);
    signed[length..length + 32].copy_from_slice(sha256(client_data_json).as_ref());
    let digest = sha256(&signed[..length + 32]);

    if !p256::verify(expected.key, &digest, r, s) {
        return Err(AssertionError::InvalidSignature);
    }
    Ok(())
}

/// Check that the client data is an assertion of `challenge`, asked for by the page whose origin
/// hashes to `origin_hash`, and not from inside another site's frame.
fn check_client_data(
    json: &[u8],
    challenge: &[u8; 32],
    origin_hash: &[u8; 32],
) -> Result<(), AssertionError> {
    let rest = json
        .strip_prefix(TYPE_AND_CHALLENGE)
        .and_then(|rest| rest.strip_prefix(&base64url(challenge)[..]))
        .and_then(|rest| rest.strip_prefix(BEFORE_ORIGIN))
        .ok_or(AssertionError::WrongChallenge)?;

    // An origin is a URL's scheme, host and port: it has no quotes, so the first one closes it.
    let end = rest
        .iter()
        .position(|&byte| byte == b'"')
        .ok_or(AssertionError::WrongOrigin)?;
    let (origin, rest) = (&rest[..end], &rest[end + 1..]);
    if sha256(origin)[..] != origin_hash[..] {
        return Err(AssertionError::WrongOrigin);
    }

    if rest.starts_with(CROSS_ORIGIN_TRUE) {
        return Err(AssertionError::CrossOrigin);
    }
    if !rest.starts_with(b",") && !rest.starts_with(b"}") {
        return Err(AssertionError::WrongOrigin);
    }
    Ok(())
}

/// 32 bytes in base64url, unpadded, as the client data carries a challenge: 43 characters.
pub fn base64url(bytes: &[u8; 32]) -> [u8; 43] {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = [0u8; 43];
    // Six bits at a time, from a window of the bits not yet written.
    let (mut window, mut held, mut written) = (0u32, 0u32, 0);
    for &byte in bytes {
        window = window << 8 | byte as u32;
        held += 8;
        while held >= 6 {
            held -= 6;
            out[written] = ALPHABET[(window >> held & 63) as usize];
            written += 1;
        }
    }
    // 256 bits leave four over, which make the last character's top bits.
    out[written] = ALPHABET[(window << (6 - held) & 63) as usize];
    out
}
