//! The account, from a passkey's operations to the session keys they open.
//!
//! A session payment must be the account's root invocation, so `as_account` opens the account's
//! own frame as the root, with a source-address auth claim, and calls the method on the contract's
//! state directly. The mock does not check signatures, so [`Fixture::chain_accepts`] is the other
//! half: it asks the native executor's own verifier whether a really signed transaction to the
//! account would be admitted, against the keys the chain has registered for it.

mod common;

use common::*;
use ed25519_dalek::{Signer as _, SigningKey};
use passkey::webauthn::AssertionError;
use passkey::*;
use std::cell::Cell;
use std::panic::AssertUnwindSafe;
use thruput_domain_separator::transaction_signature_preimage;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;
use thruput_signed_op_if::{Operation, SignedOpError};
use thruput_signing::{BuildCallTransaction, build_call_transaction};
use thruput_xdr::auth_claim::{AuthClaim_source_address_claim, AuthVerifyErrorCode};
use thruput_xdr::transaction::{DecoratedSignature, SignedTransaction};

const ROOT: ContractAddress = ContractAddress::new([0x10; 32]);
const ACCOUNT: ContractAddress = ContractAddress::new([0x20; 32]);
const RELAYER: ContractAddress = ContractAddress::new([0x30; 32]);
const SHOP: ContractAddress = ContractAddress::new([0x40; 32]);

/// The native token, which pays tips, and which the tests' sessions pay in.
const NATIVE: Address<ERC20Client> = Address::new(ADDRESS_NATIVE_TOKEN);

/// What the account starts with.
const FUNDS: i64 = 1_000_000;

/// What each operation pays its relayer, in native tokens.
const TIP: i128 = 50;

/// How long a test session lasts.
const SESSION_LENGTH: TimeSpan = TimeSpan::from_mins(15);

/// The first block's time.
fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn session_key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn public_key(key: &SigningKey) -> Ed25519PublicKey {
    Ed25519PublicKey::from(key.verifying_key().to_bytes())
}

struct Fixture {
    env: TestEnvironmentHandle,
    passkey: Signer,
    code: MockContract,
    /// The next operation's nonce.
    nonce: Cell<u64>,
}

impl Fixture {
    /// An account with `FUNDS` native tokens, whose passkey is on `wallet.example`.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let code = passkey::register_mock_contract(&env);
        code.deploy_contract_to(&ACCOUNT);
        env.setup_grant_storage_tokens(&ACCOUNT, FUNDS);

        let passkey = Signer::new(b"a passkey");
        let key = passkey.public_key();
        env.transact(|tx| {
            tx.call(&ROOT).run(move || {
                PasskeyAccountClient::new(&ACCOUNT).initialize(
                    key,
                    RP_ID.as_bytes(),
                    ORIGIN.as_bytes(),
                )
            })
        })
        .assert_success();
        env.advance_block();

        Self {
            env,
            passkey,
            code,
            nonce: Cell::new(1),
        }
    }

    fn height(&self) -> i64 {
        let result = self.env.transact(|tx| tx.call(&ROOT).run(get_block_height));
        result.assert_success();
        result.assert_return_as::<BlockHeight>().as_blocks()
    }

    /// `action`, as an operation the next 100 blocks may carry out, naming `RELAYER` and `TIP`.
    fn operation(&self, action: Action) -> Operation<Request> {
        let nonce = self.nonce.get();
        self.nonce.set(nonce + 1);
        let request = Request {
            relayer: RELAYER,
            tip: TIP,
            action,
        };
        operation(&request, self.height() + 100, nonce)
    }

    /// The passkey's assertion of `op`, through the default browser.
    fn sign(&self, op: &Operation<Request>) -> Assertion {
        Browser::default().assert(&self.passkey, &challenge(ACCOUNT, op))
    }

    /// Submit `op` with `assertion`, as `who`, in a block of its own.
    fn submit_as(
        &self,
        who: ContractAddress,
        op: Operation<Request>,
        assertion: Assertion,
    ) -> TransactResult {
        let result = self.send_as(who, op, assertion);
        self.env.advance_block();
        result
    }

    /// Submit `op` with `assertion`, as `who`, leaving the block open.
    fn send_as(
        &self,
        who: ContractAddress,
        op: Operation<Request>,
        assertion: Assertion,
    ) -> TransactResult {
        self.env.transact(|tx| {
            tx.call(&who).run(move || {
                PasskeyAccountClient::new(&ACCOUNT).execute(
                    op,
                    &assertion.authenticator_data,
                    &assertion.client_data_json,
                    assertion.signature,
                )
            })
        })
    }

    /// Sign `action` with the passkey and have the relayer submit it.
    fn execute(&self, action: Action) -> TransactResult {
        let op = self.operation(action);
        let assertion = self.sign(&op);
        self.submit_as(RELAYER, op, assertion)
    }

    /// Open a session for `key` that may pay `limit` native tokens over `SESSION_LENGTH`.
    fn open_session(&self, key: &SigningKey, limit: i128) {
        self.execute(Action::OpenSession(SessionTerms {
            key: public_key(key),
            token: NATIVE,
            limit,
            expires: self.now() + SESSION_LENGTH,
        }))
        .assert_success();
    }

    /// Run `op` as the account's root invocation, as a transaction the session key signed. The
    /// block is left open.
    fn as_account<T: WriteXDR>(&self, op: impl FnOnce(&mut PasskeyAccount) -> T) -> TransactResult {
        let claim = AuthClaim::kSourceAddressAuthData {
            source_address_claim: AuthClaim_source_address_claim {
                allowed_keys: 1 << SESSION_SLOT,
                required_weight: SESSION_WEIGHT,
            },
        };
        self.env
            .transaction()
            .with_auth_claim(claim)
            .transact(|tx| {
                tx.call(&ACCOUNT).run(AssertUnwindSafe(move || {
                    let mut state = thruput_sdk::storage::contract_state_root::<PasskeyAccount>();
                    op(&mut state)
                }))
            })
    }

    /// A session payment of `amount` to the shop, in a block of its own.
    fn pay(&self, amount: i128) -> TransactResult {
        let result = self.as_account(|account| account.pay(SHOP, amount));
        self.env.advance_block();
        result
    }

    /// Run `f` as `who`, require it to succeed, and return what it returned.
    fn call<R: WriteXDR + ReadXDROwned>(&self, who: ContractAddress, f: impl FnOnce() -> R) -> R {
        let result = self
            .env
            .transact(|tx| tx.call(&who).run(AssertUnwindSafe(f)));
        result.assert_success();
        self.env.advance_block();
        result.assert_return_as()
    }

    fn now(&self) -> TimePoint {
        self.call(ROOT, get_block_timepoint)
    }

    fn balance(&self, who: ContractAddress) -> i128 {
        self.call(ROOT, move || NATIVE.client().get_balance_of(&who))
    }

    fn session(&self) -> Option<SessionState> {
        self.call(ROOT, || PasskeyAccountClient::new(&ACCOUNT).session())
    }

    /// The key the chain has registered at the session slot, and its weight.
    fn registered(&self) -> Option<(PublicKey, u32)> {
        let auth = self.env.get_snapshot_auth_data(&ACCOUNT)?;
        auth.public_keys[SESSION_SLOT as usize]
            .as_ref()
            .map(|config| (config.key.clone(), config.max_weight))
    }

    /// Whether the chain would admit a transaction to the account signed by `keys`.
    fn chain_accepts(&self, keys: &[&SigningKey]) -> bool {
        let tx = build_call_transaction(BuildCallTransaction {
            invoked_address: ACCOUNT,
            entrypoint: ContractEntrypointID::from([0x5A; 8]),
            calldata: vec![],
            gas_limit: 1_000_000,
            block_expiry_height: self.height() + 100,
            nonce: 1,
            auth_claim: AuthClaim::kSourceAddressAuthData {
                source_address_claim: AuthClaim_source_address_claim {
                    allowed_keys: 1 << SESSION_SLOT,
                    required_weight: 0,
                },
            },
        });
        let preimage = transaction_signature_preimage(&thruput_sdk::test_network_hash(), &tx)
            .expect("encoding the signature preimage");
        let signatures: Vec<DecoratedSignature> = keys
            .iter()
            .map(|key| DecoratedSignature {
                public_key_id: SESSION_SLOT,
                signature: Signature::Ed25519 {
                    ed25519: Ed25519Signature::from(key.sign(&preimage).to_bytes()),
                },
            })
            .collect();
        let stx = SignedTransaction {
            tx,
            signatures: signatures.try_into().expect("fits"),
            pubkey_claim_key: None,
        };
        self.env.verify_signed_transaction_auth(&stx) == AuthVerifyErrorCode(0)
    }
}

fn pay_the_shop(amount: i128) -> Action {
    Action::Pay(Payment {
        token: NATIVE,
        to: SHOP,
        amount,
    })
}

// ---------------------------------------------------------------- the passkey

#[test]
fn a_passkey_must_be_on_the_curve_and_is_taken_once() {
    let f = Fixture::new();
    let mut key = f.passkey.public_key();
    let initialize = |key: P256PublicKey| {
        f.env.transact(|tx| {
            tx.call(&ROOT).run(move || {
                PasskeyAccountClient::new(&ACCOUNT).initialize(
                    key,
                    RP_ID.as_bytes(),
                    ORIGIN.as_bytes(),
                )
            })
        })
    };
    refused(&initialize(key), PasskeyError::AlreadyInitialized);

    let fresh = ContractAddress::new([0x21; 32]);
    f.code.deploy_contract_to(&fresh);
    key.y[31] ^= 1;
    let result = f.env.transact(|tx| {
        tx.call(&ROOT).run(move || {
            PasskeyAccountClient::new(&fresh).initialize(
                key,
                b"wallet.example",
                b"https://wallet.example",
            )
        })
    });
    refused(&result, PasskeyError::NotOnCurve);
}

// Before a session opens, the chain admits no transaction for the account at all: no key is
// registered, and the required weight is one.
#[test]
fn the_chain_admits_nothing_before_a_session() {
    let f = Fixture::new();
    assert_eq!(f.registered(), None);
    assert!(!f.chain_accepts(&[]));
    assert!(!f.chain_accepts(&[&session_key(1)]));
}

#[test]
fn the_passkey_pays_and_the_relayer_is_tipped() {
    let f = Fixture::new();
    f.execute(pay_the_shop(700)).assert_success();
    assert_eq!(f.balance(SHOP), 700);
    assert_eq!(f.balance(RELAYER), TIP);
    assert_eq!(f.balance(ACCOUNT), i128::from(FUNDS) - 700 - TIP);
}

#[test]
fn the_account_computes_the_challenge_the_client_does() {
    let f = Fixture::new();
    let op = f.operation(pay_the_shop(1));
    let expected = challenge(ACCOUNT, &op);
    let computed = f.call(ROOT, || PasskeyAccountClient::new(&ACCOUNT).challenge(op));
    assert_eq!(*computed, expected);
}

#[test]
fn an_operation_runs_once() {
    let f = Fixture::new();
    let op = f.operation(pay_the_shop(1));
    let assertion = f.sign(&op);
    f.submit_as(RELAYER, copy(&op), assertion.clone())
        .assert_success();
    refused(
        &f.submit_as(RELAYER, op, assertion),
        SignedOpError::AlreadyConsumed,
    );
    assert_eq!(f.balance(SHOP), 1);
}

// Nonces need no order, so two operations the passkey signed land in one block.
#[test]
fn two_operations_land_in_one_block() {
    let f = Fixture::new();
    let first = f.operation(pay_the_shop(1));
    let second = f.operation(pay_the_shop(2));
    let (first_assertion, second_assertion) = (f.sign(&first), f.sign(&second));
    f.send_as(RELAYER, first, first_assertion).assert_success();
    f.send_as(RELAYER, second, second_assertion)
        .assert_success();
    f.env.advance_block();
    assert_eq!(f.balance(SHOP), 3);
    assert_eq!(f.balance(RELAYER), 2 * TIP);
}

// Two copies of one operation in one block both find it unconsumed. The exclusive write of its
// pair makes the second conflict, so it pays, and tips, once.
#[test]
fn two_copies_in_one_block_run_once() {
    let f = Fixture::new();
    let op = f.operation(pay_the_shop(1));
    let assertion = f.sign(&op);
    f.send_as(RELAYER, copy(&op), assertion.clone())
        .assert_success();
    f.send_as(RELAYER, op, assertion).assert_commit_failed();
    f.env.advance_block();
    assert_eq!(f.balance(SHOP), 1);
    assert_eq!(f.balance(RELAYER), TIP);
}

// The operation names its relayer. Anyone else who copies it from the mempool is refused before
// the signature is checked, so cannot take the relayer's tip.
#[test]
fn only_the_named_relayer_submits() {
    let f = Fixture::new();
    let op = f.operation(pay_the_shop(1));
    let assertion = f.sign(&op);
    refused(
        &f.submit_as(
            ContractAddress::named("copycat"),
            copy(&op),
            assertion.clone(),
        ),
        PasskeyError::WrongRelayer,
    );
    f.submit_as(RELAYER, op, assertion).assert_success();
}

#[test]
fn an_expired_operation_is_refused_and_can_be_pruned() {
    let f = Fixture::new();
    let request = Request {
        relayer: RELAYER,
        tip: TIP,
        action: pay_the_shop(1),
    };
    let expiry = f.height() + 1;
    let op = operation(&request, expiry, 7);
    let assertion = f.sign(&op);

    // It runs, and its pair is kept while it could run again.
    f.submit_as(RELAYER, copy(&op), assertion.clone())
        .assert_success();
    let prune = |f: &Fixture| {
        f.env.transact(|tx| {
            tx.call(&ROOT).run(move || {
                PasskeyAccountClient::new(&ACCOUNT).prune(BlockHeight::from_blocks(expiry), 7)
            })
        })
    };
    refused(&prune(&f), SignedOpError::NotYetExpired);
    f.env.advance_block();

    // Past its expiry, anyone may forget it: it is refused as expired all the same.
    prune(&f).assert_success();
    f.env.advance_block();
    refused(&f.submit_as(RELAYER, op, assertion), SignedOpError::Expired);
}

// Each part of the assertion is checked, and refused with its own error.
#[test]
fn the_assertion_must_be_this_passkeys_on_this_site() {
    let f = Fixture::new();
    let browsers = [
        (
            Browser {
                rp_id: "evil.example".into(),
                ..Browser::default()
            },
            AssertionError::WrongRelyingParty,
        ),
        (
            Browser {
                origin: "https://evil.example".into(),
                ..Browser::default()
            },
            AssertionError::WrongOrigin,
        ),
        (
            Browser {
                // A subdomain of the relying party: the passkey would sign, but the account
                // trusts one origin.
                origin: "https://shop.wallet.example".into(),
                ..Browser::default()
            },
            AssertionError::WrongOrigin,
        ),
        (
            Browser {
                // Present, but not verified: a tap, with no biometric or PIN.
                flags: 0x01,
                ..Browser::default()
            },
            AssertionError::NotUserVerified,
        ),
        (
            Browser {
                cross_origin: true,
                ..Browser::default()
            },
            AssertionError::CrossOrigin,
        ),
    ];
    for (browser, expected) in browsers {
        let op = f.operation(pay_the_shop(1));
        let assertion = browser.assert(&f.passkey, &challenge(ACCOUNT, &op));
        refused(&f.submit_as(RELAYER, op, assertion), expected);
    }

    // An assertion of another operation.
    let op = f.operation(pay_the_shop(1));
    let other = f.operation(pay_the_shop(999_999));
    let assertion = f.sign(&other);
    refused(
        &f.submit_as(RELAYER, op, assertion),
        AssertionError::WrongChallenge,
    );

    // Another passkey's signature.
    let op = f.operation(pay_the_shop(1));
    let assertion = Browser::default().assert(&Signer::new(b"another"), &challenge(ACCOUNT, &op));
    refused(
        &f.submit_as(RELAYER, op, assertion),
        AssertionError::InvalidSignature,
    );

    // Too short to hold the relying party, the flags and the counter.
    let op = f.operation(pay_the_shop(1));
    let mut assertion = f.sign(&op);
    assertion.authenticator_data.truncate(36);
    refused(
        &f.submit_as(RELAYER, op, assertion),
        AssertionError::Malformed,
    );

    assert_eq!(f.balance(SHOP), 0);
}

// ---------------------------------------------------------------- sessions

#[test]
fn a_session_registers_its_key_with_the_chain() {
    let f = Fixture::new();
    let key = session_key(1);
    f.open_session(&key, 500);

    assert_eq!(
        f.registered(),
        Some((
            PublicKey::Ed25519 {
                ed25519: public_key(&key)
            },
            SESSION_WEIGHT
        ))
    );
    assert!(f.chain_accepts(&[&key]));
    assert!(!f.chain_accepts(&[&session_key(2)]));

    let state = f.session().unwrap();
    assert_eq!(state.session.key, public_key(&key));
    assert_eq!(state.remaining, 500);
}

#[test]
fn a_session_pays_up_to_its_limit() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);

    let paid = f.pay(300);
    paid.assert_success();
    assert!(paid.assert_return_as::<bool>());
    refused(&f.pay(201), PasskeyError::OverLimit);
    f.pay(200).assert_success();

    assert_eq!(f.balance(SHOP), 500);
    assert_eq!(f.session().unwrap().remaining, 0);
    refused(&f.pay(1), PasskeyError::OverLimit);
}

// Two payments in one block each see the limit as it was at the block's start. Each passes alone;
// the runtime lets in only as many as the limit covers.
#[test]
fn payments_in_one_block_share_the_limit() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);

    f.as_account(|account| account.pay(SHOP, 300))
        .assert_success();
    f.as_account(|account| account.pay(SHOP, 300))
        .assert_commit_failed();
    f.as_account(|account| account.pay(SHOP, 200))
        .assert_success();
    f.env.advance_block();

    assert_eq!(f.balance(SHOP), 500);
    assert_eq!(f.session().unwrap().remaining, 0);
}

// A session key that outlives its session gets one transaction in: the one that ends it.
#[test]
fn an_expired_session_ends_at_its_next_payment() {
    let f = Fixture::new();
    let key = session_key(1);
    f.open_session(&key, 500);

    f.env.advance_block_at(f.now() + SESSION_LENGTH);
    let paid = f.pay(1);
    paid.assert_success();
    assert!(!paid.assert_return_as::<bool>());
    paid.assert_emitted::<SessionEnded>(&ACCOUNT, |e| e.payload().key == public_key(&key));

    assert_eq!(f.balance(SHOP), 0);
    assert_eq!(f.session(), None);
    assert_eq!(f.registered(), None);
    assert!(!f.chain_accepts(&[&key]));
}

#[test]
fn anyone_closes_an_expired_session() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);
    let close = |f: &Fixture| {
        let result = f.env.transact(|tx| {
            tx.call(&ContractAddress::named("anyone"))
                .run(|| PasskeyAccountClient::new(&ACCOUNT).close_session())
        });
        f.env.advance_block();
        result
    };

    refused(&close(&f), PasskeyError::SessionNotExpired);
    f.env.advance_block_at(f.now() + SESSION_LENGTH);
    close(&f).assert_success();
    assert_eq!(f.registered(), None);
    refused(&close(&f), PasskeyError::NoSession);
}

// The session key may end its own session early, as may the passkey.
#[test]
fn a_session_ends_early_from_either_key() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);
    f.as_account(|account| account.close_session())
        .assert_success();
    f.env.advance_block();
    assert_eq!(f.registered(), None);

    f.open_session(&session_key(2), 500);
    f.execute(Action::EndSession).assert_success();
    assert_eq!(f.registered(), None);
    assert_eq!(f.session(), None);
}

#[test]
fn a_new_session_replaces_the_old() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);
    f.pay(100).assert_success();
    f.open_session(&session_key(2), 50);

    assert!(!f.chain_accepts(&[&session_key(1)]));
    assert!(f.chain_accepts(&[&session_key(2)]));
    assert_eq!(f.session().unwrap().remaining, 50);
}

// A session change and a session payment in one block. The change deletes the budget the payment
// takes from, so whichever comes second conflicts: the account ends the block with the old session
// less the payment, or with the new session, or none, whole. The new limit equals what the old
// session has left, which a single shared budget cell would merge with the payment.
#[test]
fn a_session_change_and_a_payment_in_one_block_do_not_mix() {
    for replace in [true, false] {
        for payment_first in [true, false] {
            let f = Fixture::new();
            f.open_session(&session_key(1), 500);
            let change = f.operation(if replace {
                Action::OpenSession(SessionTerms {
                    key: public_key(&session_key(2)),
                    token: NATIVE,
                    limit: 500,
                    expires: f.now() + SESSION_LENGTH,
                })
            } else {
                Action::EndSession
            });
            let assertion = f.sign(&change);
            let pay = || f.as_account(|account| account.pay(SHOP, 100));

            if payment_first {
                pay().assert_success();
                f.send_as(RELAYER, change, assertion).assert_commit_failed();
            } else {
                f.send_as(RELAYER, change, assertion).assert_success();
                pay().assert_commit_failed();
            }
            f.env.advance_block();

            let (paid, key, remaining) = match (payment_first, replace) {
                (true, _) => (100, Some(1), Some(400)),
                (false, true) => (0, Some(2), Some(500)),
                (false, false) => (0, None, None),
            };
            assert_eq!(f.balance(SHOP), paid);
            let session = f.session();
            assert_eq!(
                session.map(|state| state.session.key),
                key.map(|seed| public_key(&session_key(seed)))
            );
            assert_eq!(session.map(|state| state.remaining), remaining);
            assert_eq!(f.registered().is_some(), key.is_some());
        }
    }
}

#[test]
fn a_session_must_end_after_it_starts() {
    let f = Fixture::new();
    let result = f.execute(Action::OpenSession(SessionTerms {
        key: public_key(&session_key(1)),
        token: NATIVE,
        limit: 500,
        expires: f.now(),
    }));
    refused(&result, PasskeyError::AlreadyExpired);
}

// A session payment from another contract's frame was not signed by the session key.
#[test]
fn a_session_payment_takes_the_root_invocation() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);
    let result = f.env.transact(|tx| {
        tx.call(&ContractAddress::named("someone"))
            .run(|| PasskeyAccountClient::new(&ACCOUNT).pay(SHOP, 1))
    });
    refused(&result, PasskeyError::NotRootInvocation);
}

#[test]
fn amounts_cannot_be_negative() {
    let f = Fixture::new();
    f.open_session(&session_key(1), 500);
    refused(&f.pay(-1), PasskeyError::NegativeAmount);
    refused(&f.execute(pay_the_shop(-1)), PasskeyError::NegativeAmount);
    assert_eq!(f.session().unwrap().remaining, 500);
}
