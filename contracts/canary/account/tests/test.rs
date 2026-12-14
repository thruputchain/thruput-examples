//! The account's two keys, before and after its canary sees a curve fall.
//!
//! Every state-changing account entry point but `retire_classical` must be the root invocation, so
//! `as_account` opens the account's own frame as the root, with the auth claim the test wants, and
//! calls the method on the contract's state directly. The mock does not verify signatures, so the
//! claim's `required_weight` is the whole input there. [`chain_accepts`] is the other half: it asks
//! the native executor's own verifier whether a really signed transaction to the account would be
//! admitted, against the keys the chain has registered for it.

// The curves, and the solver for the small ones, that the canary's tests use.
#[path = "../../canary/tests/common/mod.rs"]
mod common;

use canary::*;
use canary_account::*;
use common::*;
use ed25519_dalek::{Signer, SigningKey};
use std::panic::AssertUnwindSafe;
use thruput_domain_separator::transaction_signature_preimage;
use thruput_sdk::call::RawCallError;
use thruput_sdk::*;
use thruput_signing::{BuildCallTransaction, MlDsa65Signer, Signer as _, build_call_transaction};
use thruput_xdr::auth_claim::{AuthClaim_source_address_claim, AuthVerifyErrorCode};
use thruput_xdr::transaction::{DecoratedSignature, SignedTransaction};

const ROOT: ContractAddress = ContractAddress::new([0x10; 32]);
const ACCOUNT: ContractAddress = ContractAddress::new([0x20; 32]);
const TOKEN: Address<token::TokenClient> = Address::new(ContractAddress::new([0x30; 32]));
const RECEIVER: ContractAddress = ContractAddress::new([0x40; 32]);
const CANARY: Address<CanaryClient> = Address::new(ContractAddress::new([0x50; 32]));

const CLASSICAL_SEED: [u8; 32] = [0x11; 32];
/// A FIPS 204 key-generation seed.
const POST_QUANTUM_SEED: [u8; 32] = [0x44; 32];

const MINTED: i128 = 1_000;

fn classical_key() -> Ed25519PublicKey {
    Ed25519PublicKey::from(
        SigningKey::from_bytes(&CLASSICAL_SEED)
            .verifying_key()
            .to_bytes(),
    )
}

fn post_quantum_key() -> PublicKey {
    MlDsa65Signer::from_seed(&POST_QUANTUM_SEED).public_key()
}

/// A key that signs a transaction to the account.
#[derive(Clone, Copy)]
enum Key {
    Classical,
    PostQuantum,
}

impl Key {
    fn slot(self) -> u32 {
        match self {
            Key::Classical => CLASSICAL_SLOT,
            Key::PostQuantum => POST_QUANTUM_SLOT,
        }
    }

    fn sign(self, preimage: &[u8]) -> Signature {
        match self {
            Key::Classical => Signature::Ed25519 {
                ed25519: Ed25519Signature::from(
                    SigningKey::from_bytes(&CLASSICAL_SEED)
                        .sign(preimage)
                        .to_bytes(),
                ),
            },
            Key::PostQuantum => MlDsa65Signer::from_seed(&POST_QUANTUM_SEED)
                .sign(preimage)
                .expect("ML-DSA-65 signing"),
        }
    }
}

/// A source-address claim asking for `weight`, from any registered key.
fn claim(weight: u32) -> AuthClaim {
    AuthClaim::kSourceAddressAuthData {
        source_address_claim: AuthClaim_source_address_claim {
            allowed_keys: 0b11,
            required_weight: weight,
        },
    }
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 3],
}

impl Fixture {
    /// A canary, and an account watching it for a fall of `trigger_bits`, holding `MINTED` of a
    /// token.
    fn new(trigger_bits: u32) -> Self {
        let env = TestEnvironment::no_cost();
        let account = canary_account::register_mock_contract(&env);
        account.deploy_contract_to(&ACCOUNT);
        let canary = canary::register_mock_contract(&env);
        canary.deploy_contract_to(&CANARY);
        let token = token::register_mock_contract(&env);
        token.deploy_contract_to(&TOKEN);

        // Initializing needs no root invocation, so a client call from ROOT does.
        env.transact(|tx| {
            tx.call(&ROOT).run(move || {
                token::ExampleInitClient::new(&TOKEN).initialize(&ROOT);
                token::TokenMintClient::new(&TOKEN).mint(&ACCOUNT, MINTED);
                CANARY.client().initialize(Terms {
                    currency: TOKEN,
                    item_fee: 0,
                });
                CanaryAccountClient::new(&ACCOUNT).initialize(
                    CANARY,
                    trigger_bits,
                    classical_key(),
                    post_quantum_key(),
                );
            })
        })
        .assert_success();
        env.advance_block();
        Self {
            env,
            _codes: [account, canary, token],
        }
    }

    /// Run `op` as the account's root invocation, with `claim` attached.
    fn as_account<T: WriteXDR>(
        &self,
        claim: AuthClaim,
        op: impl FnOnce(&mut CanaryAccount) -> T,
    ) -> TransactResult {
        self.env
            .transaction()
            .with_auth_claim(claim)
            .transact(|tx| {
                tx.call(&ACCOUNT).run(AssertUnwindSafe(move || {
                    let mut state = thruput_sdk::storage::contract_state_root::<CanaryAccount>();
                    op(&mut state)
                }))
            })
    }

    /// Pay the receiver 1, as the account, with a transaction claiming `weight`.
    fn pay(&self, weight: u32) -> TransactResult {
        self.as_account(claim(weight), |account| account.pay(TOKEN, RECEIVER, 1))
    }

    /// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
    /// returned.
    fn call<R: WriteXDR + ReadXDROwned>(&self, who: ContractAddress, f: impl FnOnce() -> R) -> R {
        let result = self
            .env
            .transact(|tx| tx.call(&who).run(AssertUnwindSafe(f)));
        result.assert_success();
        self.env.advance_block();
        result.assert_return_as()
    }

    /// Open a rung on the 32-bit curve, solve it, and take it.
    fn fall(&self) {
        let solver = addr("solver");
        let curve = ladder_32();
        let id = self.call(solver, || CANARY.client().open(curve));
        let Puzzle::Curve(puzzle) = self
            .call(solver, || CANARY.client().rung(id))
            .unwrap()
            .puzzle
        else {
            unreachable!("a curve's rung");
        };
        let log = U256::from(Small::of(&curve).log(Small::point(&puzzle.point)));
        let salt = SHA256Hash::new([7; 32]);
        let canary = CANARY.into();
        self.call(solver, || {
            CANARY
                .client()
                .commit(commitment(&canary, &id, &solver, &salt, log))
        });
        self.call(solver, || CANARY.client().claim(id, log, salt));
    }

    fn config(&self) -> Config {
        self.call(ROOT, || CanaryAccountClient::new(&ACCOUNT).config())
    }

    fn received(&self) -> i128 {
        self.call(ROOT, || TOKEN.client().get_balance_of(&RECEIVER))
    }

    /// Call `retire_classical` from another contract, as anyone may.
    fn retire(&self) -> TransactResult {
        let result = self.env.transact(|tx| {
            tx.call(&addr("anyone")).run(|| {
                CanaryAccountClient::new(&ACCOUNT).retire_classical();
            })
        });
        self.env.advance_block();
        result
    }

    /// The key the chain has registered at `slot` for the account, and its weight.
    fn registered(&self, slot: u32) -> Option<(PublicKey, u32)> {
        let auth = self.env.get_snapshot_auth_data(&ACCOUNT)?;
        auth.public_keys[slot as usize]
            .as_ref()
            .map(|config| (config.key.clone(), config.max_weight))
    }

    /// Whether the chain would admit a transaction to the account claiming `weight`, signed by
    /// `keys`: the native executor's verifier checks the signatures against the keys it has
    /// registered for the account.
    fn chain_accepts(&self, keys: &[Key], weight: u32) -> bool {
        let height = self.env.transact(|tx| tx.call(&ROOT).run(get_block_height));
        height.assert_success();
        let height: BlockHeight = height.assert_return_as();
        let tx = build_call_transaction(BuildCallTransaction {
            invoked_address: ACCOUNT,
            entrypoint: ContractEntrypointID::from([0x5A; 8]),
            calldata: vec![],
            gas_limit: 1_000_000,
            block_expiry_height: *height + 100,
            nonce: 1,
            auth_claim: claim(weight),
        });
        let preimage = transaction_signature_preimage(&thruput_sdk::test_network_hash(), &tx)
            .expect("encoding the signature preimage");
        let signatures: Vec<DecoratedSignature> = keys
            .iter()
            .map(|key| DecoratedSignature {
                public_key_id: key.slot(),
                signature: key.sign(&preimage),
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

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/// The account refused with `expected`, whether called as the root or by another contract.
fn refused(result: &TransactResult, expected: AccountError) {
    result.assert_abort();
    match into_root_call_result::<()>(result) {
        Err(RawCallError::Exception(error)) => {
            assert_eq!(error.try_as::<AccountError>(), Some(expected));
        }
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

#[test]
fn initialize_registers_both_keys() {
    let f = Fixture::new(32);
    assert_eq!(
        f.registered(CLASSICAL_SLOT),
        Some((
            PublicKey::Ed25519 {
                ed25519: classical_key()
            },
            CLASSICAL_WEIGHT
        ))
    );
    assert_eq!(
        f.registered(POST_QUANTUM_SLOT),
        Some((post_quantum_key(), POST_QUANTUM_WEIGHT))
    );
    assert_eq!(
        f.config(),
        Config {
            canary: CANARY,
            trigger_bits: 32,
            retired: false,
        }
    );

    // Either key gets a transaction in. Only the post-quantum key gets in one that claims 2.
    assert!(f.chain_accepts(&[Key::Classical], CLASSICAL_WEIGHT));
    assert!(f.chain_accepts(&[Key::PostQuantum], CLASSICAL_WEIGHT));
    assert!(f.chain_accepts(&[Key::PostQuantum], POST_QUANTUM_WEIGHT));
    assert!(!f.chain_accepts(&[Key::Classical], POST_QUANTUM_WEIGHT));
}

#[test]
fn either_key_pays_until_the_canary_sees_a_fall() {
    let f = Fixture::new(32);
    f.pay(CLASSICAL_WEIGHT).assert_success();
    f.pay(POST_QUANTUM_WEIGHT).assert_success();
    refused(&f.pay(0), AccountError::InsufficientWeight);
    f.env.advance_block();
    assert_eq!(f.received(), 2);
}

// Once the canary has seen a 32-bit curve fall, the account no longer takes the Ed25519 key's word
// for anything: a transaction it alone signed is admitted, and refused. The post-quantum key pays
// as before.
#[test]
fn after_the_fall_only_the_post_quantum_key_pays() {
    let f = Fixture::new(32);
    f.fall();
    refused(&f.pay(CLASSICAL_WEIGHT), AccountError::ClassicalDistrusted);
    f.pay(POST_QUANTUM_WEIGHT).assert_success();
    f.env.advance_block();
    assert_eq!(f.received(), 1);
}

// A fall smaller than the account's trigger changes nothing.
#[test]
fn a_fall_below_the_trigger_changes_nothing() {
    let f = Fixture::new(33);
    f.fall();
    f.pay(CLASSICAL_WEIGHT).assert_success();
    refused(&f.retire(), AccountError::NotBreached);
}

// After the fall anyone may take the Ed25519 key out of the account's registration, and from the
// next block the chain admits nothing it alone signs.
#[test]
fn anyone_retires_the_ed25519_key_after_the_fall() {
    let f = Fixture::new(32);
    refused(&f.retire(), AccountError::NotBreached);
    assert!(f.chain_accepts(&[Key::Classical], CLASSICAL_WEIGHT));

    f.fall();
    let retired = f.retire();
    retired.assert_success();
    retired.assert_event::<Retired>(0, |e| assert_eq!(e.payload().trigger_bits, 32));
    assert!(f.config().retired);
    assert_eq!(f.registered(CLASSICAL_SLOT), None);
    assert!(!f.chain_accepts(&[Key::Classical], CLASSICAL_WEIGHT));
    assert!(f.chain_accepts(&[Key::PostQuantum], CLASSICAL_WEIGHT));
    assert!(f.chain_accepts(&[Key::PostQuantum], POST_QUANTUM_WEIGHT));
    refused(&f.retire(), AccountError::AlreadyRetired);
}

#[test]
fn paying_takes_the_root_invocation() {
    let f = Fixture::new(32);
    let result = f
        .env
        .transaction()
        .with_auth_claim(claim(POST_QUANTUM_WEIGHT))
        .transact(|tx| {
            tx.call(&ROOT).run(|| {
                CanaryAccountClient::new(&ACCOUNT).pay(TOKEN, RECEIVER, 1);
            })
        });
    refused(&result, AccountError::NotRootInvocation);
}

#[test]
fn an_account_starts_once_with_a_post_quantum_key() {
    let f = Fixture::new(32);
    let again = f.env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            CanaryAccountClient::new(&ACCOUNT).initialize(
                CANARY,
                32,
                classical_key(),
                post_quantum_key(),
            );
        })
    });
    refused(&again, AccountError::AlreadyInitialized);

    let env = TestEnvironment::no_cost();
    let code = canary_account::register_mock_contract(&env);
    code.deploy_contract_to(&ACCOUNT);
    let classical_twice = env.transact(|tx| {
        tx.call(&ROOT).run(|| {
            CanaryAccountClient::new(&ACCOUNT).initialize(
                CANARY,
                32,
                classical_key(),
                PublicKey::Ed25519 {
                    ed25519: classical_key(),
                },
            );
        })
    });
    refused(&classical_twice, AccountError::NotPostQuantum);
}
