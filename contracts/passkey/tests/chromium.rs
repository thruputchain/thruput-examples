//! An assertion a real browser made, carried out by the account.
//!
//! Every other test signs with this crate's own arithmetic. These bytes came from Chromium's
//! WebAuthn implementation (HeadlessChrome 158, driven by Playwright), with a virtual
//! authenticator that verifies its user: the page at `http://localhost:8765` made a passkey for
//! the relying party `localhost`, and then asked it to sign [`challenge`] of the operation below.
//! Nothing here was written by hand but the operation; the key, the authenticator data, the client
//! data and the signature (unwrapped from DER) are as Chromium returned them.

mod common;

use common::*;
use hex_literal::hex;
use passkey::webauthn::AssertionError;
use passkey::*;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const ROOT: ContractAddress = ContractAddress::new([0x10; 32]);
const ACCOUNT: ContractAddress = ContractAddress::new([0x20; 32]);
const RELAYER: ContractAddress = ContractAddress::new([0x30; 32]);

const RP_ID: &str = "localhost";
const ORIGIN: &str = "http://localhost:8765";

/// The passkey Chromium made: the last 64 bytes of `getPublicKey()`.
const KEY: P256PublicKey = P256PublicKey {
    x: hex!("43c3492ada60d636f1ad7e505332433e0d2c1aa85537653706d574584f9f675b"),
    y: hex!("61133366eb5f55f68df4d7df2cd59c5d12f338b9f14be9af7855e80488067cc6"),
};

/// `sha256("localhost")`, then the flags (user present and verified), then a counter of 2.
const AUTHENTICATOR_DATA: [u8; 37] =
    hex!("49960de5880e8c687434170f6476605b8fe4aeb9a28632c7995cf3ba831d97630500000002");

const CLIENT_DATA_JSON: &str = r#"{"type":"webauthn.get","challenge":"g9Ew4hYcdqK3v7f3AI4ctAg9Qg6Oembsjprkbg059-M","origin":"http://localhost:8765","crossOrigin":false}"#;

const SIGNATURE: P256Signature = P256Signature {
    r: hex!("d4d01039246c2aab7ddf2bb18a9395ffe93019cd183565590987c1b0d1441337"),
    s: hex!("4bb3c545ebfe7adc5e6ae8c077113f9c526a99cd739936e4fe494315096ebcae"),
};

/// The operation's expiry height.
const EXPIRY: i64 = 1_000_000;

/// The operation's nonce.
const NONCE: u64 = 1;

/// The body of the operation: the session the passkey opened.
fn request() -> Request {
    Request {
        relayer: RELAYER,
        tip: 0,
        action: Action::OpenSession(SessionTerms {
            key: Ed25519PublicKey::from([7; 32]),
            token: Address::new(ADDRESS_NATIVE_TOKEN),
            limit: 1_000,
            expires: TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_086_400),
        }),
    }
}

// The client data carries, in base64url, the challenge the account computes for the operation.
#[test]
fn chromium_signed_the_operations_challenge() {
    let op = operation(&request(), EXPIRY, NONCE);
    let encoded = passkey::webauthn::base64url(&challenge(ACCOUNT, &op));
    assert!(CLIENT_DATA_JSON.contains(std::str::from_utf8(&encoded).unwrap()));
}

#[test]
fn the_account_carries_out_chromiums_assertion() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000));
    let code = passkey::register_mock_contract(&env);
    code.deploy_contract_to(&ACCOUNT);
    env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            PasskeyAccountClient::new(&ACCOUNT).initialize(KEY, RP_ID.as_bytes(), ORIGIN.as_bytes())
        })
    })
    .assert_success();
    env.advance_block();

    let submit = |client_data_json: String| {
        let result = env.transact(|tx| {
            tx.call(&RELAYER).run(move || {
                PasskeyAccountClient::new(&ACCOUNT).execute(
                    operation(&request(), EXPIRY, NONCE),
                    &AUTHENTICATOR_DATA,
                    client_data_json.as_bytes(),
                    SIGNATURE,
                )
            })
        });
        env.advance_block();
        result
    };

    // The client data with a byte added, which no longer hashes to what Chromium signed.
    refused(
        &submit(CLIENT_DATA_JSON.replace("false", "false ")),
        AssertionError::InvalidSignature,
    );

    let result = submit(CLIENT_DATA_JSON.into());
    result.assert_success();
    result.assert_emitted::<SessionOpened>(&ACCOUNT, |e| e.payload().limit == 1_000);
}
