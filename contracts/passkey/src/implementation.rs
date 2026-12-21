use crate::p256;
use crate::webauthn::{self, AssertionError, Expected};
use thruput_domain_separator::SignedOp as SignedOpPreimage;
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Deletable, Map, NNInt, Value};
use thruput_sdk::sys::{SyscallErrorCode, SyscallNo};
use thruput_sdk::types::transaction::Uniquifier;
use thruput_sdk::*;
use thruput_signed_op_if::{Operation, SignedOpError};

/// The slot the session key takes among the account's chain-registered keys. It is the only key
/// the chain knows for the account.
pub const SESSION_SLOT: u32 = 0;

/// The session key's weight, and the weight the chain requires: one key's.
pub const SESSION_WEIGHT: u32 = 1;

/// The gas to give [`execute`](PasskeyAccount::execute): the RV32 tests measure 9.3 million at
/// most, nearly all of it the P-256 check, and this leaves some room.
pub const EXECUTE_GAS: u64 = 16_000_000;

/// A P-256 public key, as WebAuthn reports it when a passkey is made: big-endian coordinates.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct P256PublicKey {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

/// A P-256 signature: big-endian `r` and `s`. A browser returns it DER-encoded; the client
/// unwraps the two numbers.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct P256Signature {
    pub r: [u8; 32],
    pub s: [u8; 32],
}

/// The account's passkey, and the site it signs for.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Passkey {
    pub key: P256PublicKey,
    /// `sha256` of the relying party's ID: the domain the passkey was made for.
    pub rp_id_hash: SHA256Hash,
    /// `sha256` of the one origin, such as `https://wallet.example`, whose pages may ask it to
    /// sign.
    pub origin_hash: SHA256Hash,
}

/// What a session may do, as the passkey signs it.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct SessionTerms {
    /// The session key: an Ed25519 key the client made for this session, and holds.
    pub key: Ed25519PublicKey,
    /// The one token the session may pay in.
    pub token: Address<ERC20Client>,
    /// How much of it the session may pay, in all.
    pub limit: i128,
    /// When the session ends.
    pub expires: TimePoint,
}

/// A payment from the account.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Payment {
    pub token: Address<ERC20Client>,
    pub to: ContractAddress,
    pub amount: i128,
}

/// What the passkey can ask of the account.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Action {
    /// Start a session on these terms, ending any other.
    OpenSession(SessionTerms) = 0,
    /// Make a payment, of any token and any size.
    Pay(Payment) = 1,
    /// End the session now.
    EndSession = 2,
}

/// The body of an operation the passkey signs.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Request {
    /// The one address that may submit the operation.
    pub relayer: ContractAddress,
    /// What the account pays it for submitting, in native tokens, once the operation succeeds.
    pub tip: i128,
    pub action: Action,
}

/// A session, as the account keeps it. What it may still pay is kept beside it, under its number.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Session {
    pub key: Ed25519PublicKey,
    pub token: Address<ERC20Client>,
    pub expires: TimePoint,
    /// Which session this is: one more than the last to open.
    pub number: u64,
}

/// A session, and what it may still pay.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct SessionState {
    pub session: Session,
    pub remaining: i128,
}

/// Why the account refused.
#[contract_exception]
pub enum PasskeyError {
    /// The account has no passkey yet.
    NotInitialized = 1,
    /// The account has its passkey already.
    AlreadyInitialized = 2,
    /// The passkey's public key is not a point on P-256.
    NotOnCurve = 3,
    /// The operation names another relayer.
    WrongRelayer = 4,
    /// A tip, a limit or an amount below zero.
    NegativeAmount = 5,
    /// A session that would end before it starts.
    AlreadyExpired = 6,
    /// There is no session.
    NoSession = 7,
    /// A session payment beyond what the session may still pay.
    OverLimit = 8,
    /// Called from another contract's frame. The chain checks a transaction's signatures against
    /// the address it invokes, so only a root invocation was signed by the session key.
    NotRootInvocation = 9,
    /// Only the session key may end a session before it expires.
    SessionNotExpired = 10,
}

/// A session started.
#[derive(Event, Clone, Debug)]
pub struct SessionOpened {
    pub key: Ed25519PublicKey,
    #[topic]
    pub token: ContractAddress,
    pub limit: i128,
    pub expires: TimePoint,
}

/// A session ended: its key is no longer registered.
#[derive(Event, Clone, Debug)]
pub struct SessionEnded {
    pub key: Ed25519PublicKey,
}

/// An account that a passkey signs for: Face ID, a fingerprint, a security key.
///
/// The chain checks Ed25519 and ML-DSA-65 signatures, not the P-256 signatures passkeys make, so
/// the account checks those itself, in contract code: [`execute`](Self::execute) takes an
/// operation, the WebAuthn assertion the passkey made over it, and does what it asks. Someone else
/// submits it, the relayer the operation names, and the account pays it the tip the operation
/// names.
///
/// That costs some 9 million gas an operation, too much for every payment. So the passkey can
/// instead open a session: it registers an Ed25519 key the client made as the account's one key
/// with the chain, until a time it signs, for payments up to a limit it signs. The client then
/// signs ordinary transactions for the account, which the chain admits like any other, and the
/// account checks only the session's terms.
#[thruput_sdk::storage]
pub struct PasskeyAccount {
    passkey: Value<Passkey>,
    /// The `(block_expiry_height, nonce)` pairs of the operations carried out.
    consumed: Map<Uniquifier, Value<()>>,
    session: Value<Session>,
    /// How many sessions have opened.
    sessions_opened: Value<u64>,
    /// What each session may still pay, by its number. A mergeable integer: each payment takes
    /// from it, and payments in one block add up, so the limit holds across all of them.
    ///
    /// One cell for every session, rather than one for the account, so that the last payments of
    /// a session and the budget of the next never meet in one cell: there they would merge
    /// whenever the new limit happened to equal what the old session had left.
    budgets: Map<u64, NNInt>,
}

impl PasskeyAccount {
    fn load_passkey(&self) -> Passkey {
        self.passkey
            .try_get()
            .none_if_missing()
            .or_throw(PasskeyError::NotInitialized)
    }

    fn load_session(&self) -> Session {
        self.session
            .try_get()
            .none_if_missing()
            .or_throw(PasskeyError::NoSession)
    }

    fn open_session(&mut self, terms: SessionTerms) {
        ensure(terms.limit >= 0, PasskeyError::NegativeAmount);
        ensure(
            get_block_timepoint() < terms.expires,
            PasskeyError::AlreadyExpired,
        );

        // The session key takes the one slot, replacing the last session's, if it is there. The
        // last session's budget goes with it.
        add_address_public_key(
            SESSION_SLOT,
            PublicKey::Ed25519 { ed25519: terms.key },
            SESSION_WEIGHT,
        )
        .or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
        if let Some(last) = self.session.try_get().none_if_missing() {
            self.budgets.at_mut(&last.number).delete();
        }

        let number = self
            .sessions_opened
            .try_get()
            .none_if_missing()
            .unwrap_or(0)
            + 1;
        self.sessions_opened.set(&number);
        self.session.set(&Session {
            key: terms.key,
            token: terms.token,
            expires: terms.expires,
            number,
        });
        self.budgets.at_mut(&number).set(terms.limit);
        log_event(&SessionOpened {
            key: terms.key,
            token: terms.token.into(),
            limit: terms.limit,
            expires: terms.expires,
        });
    }

    fn end_session(&mut self, session: Session) {
        remove_address_public_key(SESSION_SLOT)
            .or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
        self.session.delete();
        self.budgets.at_mut(&session.number).delete();
        log_event(&SessionEnded { key: session.key });
    }
}

#[contract(
    throws(PasskeyError, AssertionError, SignedOpError, ERC20Error),
    emits(SessionOpened, SessionEnded)
)]
impl PasskeyAccount {
    /// Take `key` as the account's passkey, made for the relying party `rp_id` (a domain, such as
    /// `wallet.example`), to sign from pages of `origin` (such as `https://wallet.example`).
    ///
    /// Open to any caller, so call it in the frame that deploys the account, as a factory does.
    pub fn initialize(&mut self, key: P256PublicKey, rp_id: &[u8], origin: &[u8]) {
        ensure(
            self.passkey.try_get().none_if_missing().is_none(),
            PasskeyError::AlreadyInitialized,
        );
        ensure(
            p256::decode_point(&key.x, &key.y).is_some(),
            PasskeyError::NotOnCurve,
        );
        // No key is registered yet, so no signature can reach this weight, and the chain admits
        // no transaction for the account until a session opens. A weight of zero would admit an
        // unsigned one.
        set_address_required_weight(SESSION_WEIGHT)
            .or_syscall_throw(SyscallNo::kWriteAddressRequiredWeight);
        self.passkey.set_exclusive(&Passkey {
            key,
            rp_id_hash: crypto::sha256(rp_id),
            origin_hash: crypto::sha256(origin),
        });
    }

    /// Carry out `op`, which the passkey signed: `authenticator_data`, `client_data_json` and
    /// `signature` are its WebAuthn assertion, the challenge of which is
    /// [`challenge`](Self::challenge)`(op)`. Only the relayer `op` names may submit it, and the
    /// account pays it `op`'s tip once the rest succeeds.
    ///
    /// The checks that cost little come first -- expiry, replay, the relayer -- so that a stale
    /// operation, a replay, or one submitted by someone else is refused before the signature is.
    pub fn execute(
        &mut self,
        op: Operation<Request>,
        authenticator_data: &[u8],
        client_data_json: &[u8],
        signature: P256Signature,
    ) {
        let passkey = self.load_passkey();
        ensure(
            get_block_height() <= op.block_expiry_height,
            SignedOpError::Expired,
        );
        let uniquifier = op.uniquifier();
        ensure(
            self.consumed
                .at(&uniquifier)
                .try_get()
                .none_if_missing()
                .is_none(),
            SignedOpError::AlreadyConsumed,
        );
        let request = decode_body(&op);
        ensure(get_caller() == request.relayer, PasskeyError::WrongRelayer);
        ensure(request.tip >= 0, PasskeyError::NegativeAmount);

        // Checked when the passkey was taken, so it decodes.
        let key =
            p256::decode_point(&passkey.key.x, &passkey.key.y).or_throw(PasskeyError::NotOnCurve);
        let expected = Expected {
            key: &key,
            rp_id_hash: &passkey.rp_id_hash,
            origin_hash: &passkey.origin_hash,
            challenge: &challenge_for(get_current_address(), &uniquifier, &request),
        };
        webauthn::check(
            &expected,
            authenticator_data,
            client_data_json,
            &signature.r,
            &signature.s,
        )
        .unwrap_or_else(|e| throw(e));

        // Exclusive: two transactions carrying the same operation in one block would both find
        // the pair unconsumed, and identical shared writes do not conflict. This one makes the
        // second conflict.
        self.consumed.at_mut_exclusive(&uniquifier).set(&());

        if request.tip > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&request.relayer, request.tip);
        }
        match request.action {
            Action::OpenSession(terms) => self.open_session(terms),
            Action::Pay(payment) => {
                ensure(payment.amount >= 0, PasskeyError::NegativeAmount);
                payment.token.client().transfer(&payment.to, payment.amount);
            }
            Action::EndSession => {
                let session = self.load_session();
                self.end_session(session);
            }
        }
    }

    /// Pay `amount` of the session's token to `to`, in a transaction the session key signed.
    /// Returns whether it paid.
    ///
    /// A session that has expired does not pay: the call ends it instead, removing its key, and
    /// returns `false`. Refusing would change nothing, and leave the key registered.
    pub fn pay(&mut self, to: ContractAddress, amount: i128) -> bool {
        ensure(is_root_invocation(), PasskeyError::NotRootInvocation);
        let session = self.load_session();
        if get_block_timepoint() >= session.expires {
            self.end_session(session);
            return false;
        }

        ensure(amount >= 0, PasskeyError::NegativeAmount);
        // Checked against what the session had at the block's start, less this payment. Two
        // payments in one block each pass that check alone, and the runtime then requires that
        // what remains after both is not below zero, or one of them does not land.
        self.budgets
            .at_mut(&session.number)
            .try_strict_inc(-amount)
            .unwrap_or_else(|_| throw(PasskeyError::OverLimit));
        session.token.client().transfer(&to, amount);
        true
    }

    /// End the session: its key is no longer registered, so the chain admits nothing it signs.
    /// The session key may end its session at any time, in a transaction it signs; anyone may end
    /// one that has expired.
    pub fn close_session(&mut self) {
        let session = self.load_session();
        ensure(
            is_root_invocation() || get_block_timepoint() >= session.expires,
            PasskeyError::SessionNotExpired,
        );
        self.end_session(session);
    }

    /// Forget a consumed operation whose expiry has passed. Anyone may: expiry alone refuses it
    /// from then on.
    pub fn prune(&mut self, block_expiry_height: BlockHeight, nonce: u64) {
        ensure(
            get_block_height() > block_expiry_height,
            SignedOpError::NotYetExpired,
        );
        self.consumed
            .at_mut(&Uniquifier {
                block_expiry_height,
                nonce,
            })
            .delete();
    }

    /// What the passkey must sign as the challenge of `op`: `sha256` of the standard
    /// signed-operation preimage, which binds the network, this account, the operation's nonce
    /// and expiry, and its body and the body's type.
    #[contract(effect = "readOnly")]
    pub fn challenge(&self, op: Operation<Request>) -> SHA256Hash {
        let request = decode_body(&op);
        SHA256Hash::from(challenge_for(
            get_current_address(),
            &op.uniquifier(),
            &request,
        ))
    }

    /// The account's passkey, and the site it signs for.
    #[contract(effect = "readOnly")]
    pub fn passkey(&self) -> Passkey {
        self.load_passkey()
    }

    /// The session, if there is one, and what it may still pay. One that has expired is listed
    /// until someone ends it.
    #[contract(effect = "readOnly")]
    pub fn session(&self) -> Option<SessionState> {
        let session = self.session.try_get().none_if_missing()?;
        Some(SessionState {
            session,
            remaining: self.budgets.at(&session.number).get(),
        })
    }
}

/// The request `op` carries, or [`SignedOpError::MalformedBody`].
fn decode_body(op: &Operation<Request>) -> Request {
    op.body
        .decode()
        .unwrap_or_else(|_| throw(SignedOpError::MalformedBody))
}

/// The challenge for `request` at `account`, under `uniquifier`.
fn challenge_for(account: ContractAddress, uniquifier: &Uniquifier, request: &Request) -> [u8; 32] {
    let preimage = SignedOpPreimage {
        network: get_network_hash(),
        verifying_contract: account,
        uniquifier: uniquifier.clone(),
        body: request,
    }
    .preimage()
    .unwrap_or_else(|_| throw(SignedOpError::MalformedBody));
    *crypto::sha256(&preimage)
}

/// Whether this frame is the transaction's root invocation.
fn is_root_invocation() -> bool {
    let mut sender = ContractAddress::from([0u8; 32]);
    matches!(
        sys::raw_GetMsgSender(&mut sender),
        Err(e) if e == SyscallErrorCode::kSyscallErrorCodeIsRootTransaction.into()
    )
}
