//! The assertion checks on their own, outside the account.

mod common;

use common::*;
use passkey::p256;
use passkey::webauthn::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// Run `f` in a transaction, where the hash host call is.
fn in_transaction<T: WriteXDR + ReadXDROwned>(f: impl FnOnce() -> T) -> T {
    let env = TestEnvironment::no_cost();
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("caller"))
            .run(AssertUnwindSafe(f))
    });
    result.assert_success();
    result.assert_return_as()
}

#[test]
fn base64url_matches_pythons() {
    let vectors: [([u8; 32], &str); 3] = [
        ([0; 32], "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        ([0xff; 32], "__________________________________________8"),
        (
            sha256(b"abc"),
            "ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0",
        ),
    ];
    for (bytes, encoded) in vectors {
        assert_eq!(&base64url(&bytes)[..], encoded.as_bytes());
    }
}

// The client data around the challenge, varied one way at a time.
#[test]
fn the_client_data_is_read_strictly() {
    let signer = Signer::new(b"a passkey");
    let public = signer.public_key();
    let key = p256::decode_point(&public.x, &public.y).unwrap();
    let challenge = [9; 32];
    let rp_id_hash = sha256(RP_ID.as_bytes());
    let origin_hash = sha256(ORIGIN.as_bytes());
    let expected = Expected {
        key: &key,
        rp_id_hash: &rp_id_hash,
        origin_hash: &origin_hash,
        challenge: &challenge,
    };
    let encoded = String::from_utf8(base64url(&challenge).to_vec()).unwrap();

    // Sign `json` as the authenticator would, and check it.
    let check_json = |json: String| {
        let assertion = Browser::default().assert(&signer, &challenge);
        let mut signed = assertion.authenticator_data.clone();
        signed.extend_from_slice(&sha256(json.as_bytes()));
        let signature = signer.sign(&sha256(&signed));
        // The error's code, which is all a transaction can return of it.
        let code = in_transaction(|| {
            check(
                &expected,
                &assertion.authenticator_data,
                json.as_bytes(),
                &signature.r,
                &signature.s,
            )
            .err()
            .map(|error| error as u32)
        });
        match code {
            None => Ok(()),
            Some(code) => Err(code),
        }
    };
    let prefix = format!(r#"{{"type":"webauthn.get","challenge":"{encoded}","origin":""#);

    // What browsers send: with or without crossOrigin, and with members after it.
    assert_eq!(check_json(format!(r#"{prefix}{ORIGIN}"}}"#)), Ok(()));
    assert_eq!(
        check_json(format!(
            r#"{prefix}{ORIGIN}","crossOrigin":false,"other":"x"}}"#
        )),
        Ok(())
    );

    // An origin that merely starts with the account's.
    assert_eq!(
        check_json(format!(r#"{prefix}{ORIGIN}.evil.example"}}"#)),
        Err(AssertionError::WrongOrigin as u32)
    );
    // A registration's client data, not an assertion's.
    assert_eq!(
        check_json(format!(
            r#"{{"type":"webauthn.create","challenge":"{encoded}","origin":"{ORIGIN}"}}"#
        )),
        Err(AssertionError::WrongChallenge as u32)
    );
    // The members in another order.
    assert_eq!(
        check_json(format!(
            r#"{{"challenge":"{encoded}","type":"webauthn.get","origin":"{ORIGIN}"}}"#
        )),
        Err(AssertionError::WrongChallenge as u32)
    );
    // Asked from a frame on another site.
    assert_eq!(
        check_json(format!(r#"{prefix}{ORIGIN}","crossOrigin":true}}"#)),
        Err(AssertionError::CrossOrigin as u32)
    );
    // Longer than any browser's.
    assert_eq!(
        check_json(format!(
            r#"{prefix}{ORIGIN}","pad":"{}"}}"#,
            "x".repeat(1024)
        )),
        Err(AssertionError::Malformed as u32)
    );
}
