//! The account contract: storage, authorization preamble, entry points.

use stellar_account_factory_if::{
    AccountInitError, StellarAccountFactoryClient, StellarAccountInitializer, account_address,
};
use thruput_erc20_if::{Amount, ERC20Client};
use thruput_erc20_permit_if::{PermitGrant, PermitRequest};
use thruput_sdk::call::{CallOutcome, ReturnBuf, contract_call};
use thruput_sdk::mintable::{encode_auth_token_node, encode_payload};
use thruput_sdk::signer::mint_opaque_auth_token;
use thruput_sdk::storage::Value;
use thruput_sdk::sys::{SyscallErrorCode, SyscallNo};
use thruput_sdk::types::{AuthTokenNode, AuthTokenPayload};
use thruput_sdk::*;

// `AccountError` is imported because the `throws = AccountError` macro attribute references it by
// name in generated code; `SignerChanged`/`ThresholdsChanged` are imported because the `log_event`
// calls in the method bodies use them directly (the `emits(...)` attribute alone would not require
// the event types to be in scope here).
use crate::{
    AccountConfig, AccountError, MAX_SIGNERS, SignerChanged, Thresholds, ThresholdsChanged,
};

#[thruput_sdk::storage]
pub struct StellarAccount {
    config: Value<AccountConfig>,
}

/// Stellar's operation categories. Low is stored but no shipped operation
/// uses it.
#[derive(Clone, Copy)]
enum Category {
    Medium,
    High,
}

impl StellarAccount {
    /// Refuse unless this frame is the transaction's root invocation. A
    /// transaction's auth claim is verified against the invoked address's
    /// registration, so a claim observed from a child frame says nothing
    /// about this account's signers.
    fn require_root_invocation() {
        let mut sender = ContractAddress::from([0u8; 32]);
        match sys::raw_GetMsgSender(&mut sender) {
            Err(e) if e == SyscallErrorCode::kSyscallErrorCodeIsRootTransaction.into() => {}
            _ => throw(AccountError::NotRootInvocation),
        }
    }

    /// Root invocation, then the claimed weight reaches `category`'s
    /// threshold. hogd already required the signers of this transaction to
    /// sum to at least the claimed weight, so this is the complete threshold
    /// check. Returns the config so callers read it once.
    fn authorize(&self, category: Category) -> AccountConfig {
        Self::require_root_invocation();
        let config = self.config.get();
        let threshold = match category {
            Category::Medium => config.thresholds.medium,
            Category::High => config.thresholds.high,
        };
        match get_auth_claim() {
            Ok(AuthClaim::kSourceAddressAuthData {
                source_address_claim,
            }) if source_address_claim.required_weight >= threshold => {}
            _ => throw(AccountError::InsufficientAuthWeight),
        }
        config
    }

    /// Register `key` at `slot` with `weight` on this address. The key may be
    /// Ed25519 or ML-DSA-65.
    fn register(slot: u32, key: &PublicKey, weight: u32) {
        add_address_public_key(slot, key.clone(), weight)
            .or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
    }

    /// The master key as a registrable key. Master keys are always Ed25519.
    fn master_public_key(config: &AccountConfig) -> PublicKey {
        PublicKey::Ed25519 {
            ed25519: config.master_key,
        }
    }

    /// Deregister `slot` on this address.
    fn deregister(slot: u32) {
        remove_address_public_key(slot).or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
    }

    /// Pin the chain-enforced required weight to the low threshold.
    fn write_chain_threshold(low: u32) {
        set_address_required_weight(low).or_syscall_throw(SyscallNo::kWriteAddressRequiredWeight);
    }

    /// The lockout guard, then the write. Every threshold must be at least 1
    /// and the sum of the mirrored weights must reach the largest of them, so
    /// every category stays satisfiable. `low` matters most: it is the
    /// chain-enforced required weight, so a `low` above the total would keep
    /// hogd from admitting any transaction again, and a `low` of 0 would let
    /// an unsigned one through. On refusal the frame reverts, including any
    /// registration syscall already issued.
    fn commit(&mut self, config: &AccountConfig) {
        let total: u64 = config.weights.iter().map(|w| u64::from(*w)).sum();
        let t = config.thresholds;
        ensure(
            t.low >= 1
                && t.medium >= 1
                && t.high >= 1
                && total >= u64::from(t.low.max(t.medium).max(t.high)),
            AccountError::WouldLockOut,
        );
        self.config.set(config);
    }

    /// A slot other than the master's, inside the table.
    fn check_signer_slot(slot: u32) {
        ensure(
            slot >= 1 && (slot as usize) < MAX_SIGNERS,
            AccountError::InvalidSlot,
        );
    }
}

#[contract]
impl StellarAccountInitializer for StellarAccount {
    fn initialize(&mut self, master_key: &Ed25519PublicKey) {
        if self.config.try_get().none_if_missing().is_some() {
            throw(AccountInitError::AlreadyInitialized);
        }
        let mut weights = [0u32; MAX_SIGNERS];
        weights[0] = 1;
        Self::register(
            0,
            &PublicKey::Ed25519 {
                ed25519: *master_key,
            },
            1,
        );
        Self::write_chain_threshold(1);
        self.config.set(&AccountConfig {
            master_key: *master_key,
            thresholds: Thresholds {
                low: 1,
                medium: 1,
                high: 1,
            },
            weights,
        });
    }
}

#[contract(
    client = StellarAccountClient,
    throws = AccountError,
    emits(SignerChanged, ThresholdsChanged),
)]
impl StellarAccount {
    /// The creation key, whether or not slot 0 is currently registered.
    #[contract(effect = "readOnly")]
    pub fn master_key(&self) -> Ed25519PublicKey {
        self.config.get().master_key
    }

    #[contract(effect = "readOnly")]
    pub fn thresholds(&self) -> Thresholds {
        self.config.get().thresholds
    }

    /// The weight registered at each slot; 0 is empty.
    #[contract(effect = "readOnly")]
    pub fn signer_weights(&self) -> [u32; MAX_SIGNERS] {
        self.config.get().weights
    }

    /// Stellar's `payment`: an ERC20 transfer from this account. The native token
    /// is the ERC20 at `thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN`.
    /// Medium threshold.
    pub fn payment(&self, asset: &Address<ERC20Client>, to: &ContractAddress, amount: Amount) {
        self.authorize(Category::Medium);
        asset.client().transfer(to, amount);
    }

    /// Stellar `set_options` adding or replacing a signer. Slot 0 is the
    /// master key and cannot be re-keyed, and the master key cannot take a
    /// second slot (that would count its weight twice). High threshold.
    ///
    /// Unlike Stellar, a signer may be an Ed25519 or an ML-DSA-65 key. The key
    /// arrives only as calldata and goes straight into the chain's
    /// registration: it is never stored here, emitted, or returned. An encoded
    /// ML-DSA-65 key is 1953 bytes, over the chain's default 1024-byte limit
    /// on a storage value, an event, and a return buffer.
    pub fn set_signer(&mut self, slot: u32, key: &PublicKey, weight: u32) {
        let mut config = self.authorize(Category::High);
        Self::check_signer_slot(slot);
        ensure(weight >= 1, AccountError::ZeroWeight);
        ensure(
            *key != Self::master_public_key(&config),
            AccountError::InvalidSlot,
        );
        Self::register(slot, key, weight);
        config.weights[slot as usize] = weight;
        self.commit(&config);
        log_event(&SignerChanged { slot, weight });
    }

    /// Stellar `set_options` removing a signer (weight 0). High threshold.
    pub fn remove_signer(&mut self, slot: u32) {
        let mut config = self.authorize(Category::High);
        Self::check_signer_slot(slot);
        ensure(
            config.weights[slot as usize] != 0,
            AccountError::InvalidSlot,
        );
        Self::deregister(slot);
        config.weights[slot as usize] = 0;
        self.commit(&config);
        log_event(&SignerChanged { slot, weight: 0 });
    }

    /// Stellar's master weight. 0 deregisters slot 0 (refused if it is
    /// already empty); any other value registers the stored master key with
    /// that weight. High threshold.
    pub fn set_master_weight(&mut self, weight: u32) {
        let mut config = self.authorize(Category::High);
        ensure(
            weight != 0 || config.weights[0] != 0,
            AccountError::InvalidSlot,
        );
        if weight == 0 {
            Self::deregister(0);
        } else {
            Self::register(0, &Self::master_public_key(&config), weight);
        }
        config.weights[0] = weight;
        self.commit(&config);
        log_event(&SignerChanged { slot: 0, weight });
    }

    /// Stellar `set_options` thresholds. `low` becomes the chain-enforced
    /// required weight. High threshold.
    pub fn set_thresholds(&mut self, low: u32, medium: u32, high: u32) {
        let mut config = self.authorize(Category::High);
        config.thresholds = Thresholds { low, medium, high };
        Self::write_chain_threshold(low);
        self.commit(&config);
        log_event(&ThresholdsChanged { low, medium, high });
    }

    /// Stellar's `create_account`: pay `starting_balance` of the factory's
    /// native token to the new account's address, then have the factory
    /// deploy and initialize it. The address is derived here from the
    /// factory's configured code hash rather than taken from the factory, and
    /// the factory's answer must match it ([`AccountError::CallFaulted`]
    /// otherwise). One frame, so a refusal anywhere leaves no trace. Medium
    /// threshold.
    pub fn create_account(
        &self,
        factory: &Address<StellarAccountFactoryClient>,
        master_key: &Ed25519PublicKey,
        starting_balance: Amount,
    ) -> ContractAddress {
        self.authorize(Category::Medium);
        let client = factory.client();
        let config = client.config();
        let predicted = account_address(factory, &config.account_code_hash, master_key);
        config
            .native_token
            .client()
            .transfer(&predicted, starting_balance);
        let created = client.create_account(master_key);
        ensure(created == predicted, AccountError::CallFaulted);
        created
    }

    /// Raw passthrough: call `entrypoint` on `target` with `calldata` as this
    /// account, returning the child's bytes. A child abort is re-raised with
    /// its own payload; a fault or a call rejected before running throws
    /// [`AccountError::CallFaulted`]. No auth tokens are forwarded. Medium
    /// threshold.
    pub fn invoke(
        &self,
        target: &ContractAddress,
        entrypoint: ContractEntrypointID,
        gas_limit: u64,
        calldata: &[u8],
    ) -> BytesM {
        self.authorize(Category::Medium);
        invoke_call(
            target,
            entrypoint,
            gas_limit,
            calldata,
            &AuthHandleBuf::new(),
        )
    }

    /// Authorize one application call with an ERC20 permit under the
    /// transaction's medium-threshold signature. The application receives
    /// one auth token addressed to it. The token contains the supplied
    /// application payload (up to 256 bytes) and one nested grant for
    /// `permit.token`. The call passes empty calldata. The entrypoint must
    /// decode the operation from the signed intent it receives.
    ///
    /// The grant's spender and maximum amount come from `permit`. Any
    /// recipient or operation-specific restriction belongs in the signed
    /// application payload and must be checked by the application. Sign only
    /// for an application and spender you trust. Where the token supports
    /// `increase_allowance_signed`, the application holding the grant may
    /// submit it to create a standing allowance for the named spender.
    pub fn invoke_with_permit(
        &self,
        target: &ContractAddress,
        entrypoint: ContractEntrypointID,
        gas_limit: u64,
        authorization_payload: &[u8],
        permit: &PermitRequest,
    ) -> BytesM {
        self.authorize(Category::Medium);
        let zero_address = ContractAddress::from([0u8; 32]);
        ensure(
            *target != zero_address
                && permit.token != zero_address
                && permit.spender != zero_address
                && permit.amount > 0
                && gas_limit > 0,
            AccountError::InvalidPermitCall,
        );
        let payload = AuthTokenPayload::from(
            thruput_sdk::xdr::BytesM::try_from(authorization_payload)
                .or_throw(AccountError::InvalidPermitCall),
        );
        let grant = AuthTokenNode {
            consumer_address: permit.token,
            payload: encode_payload(&PermitGrant {
                spender: permit.spender,
                amount: permit.amount,
            }),
            child_nodes: Default::default(),
        };
        let intent = AuthTokenNode {
            consumer_address: *target,
            payload,
            child_nodes: [grant]
                .as_slice()
                .try_into()
                .or_throw(AccountError::InvalidPermitCall),
        };
        let signed =
            mint_opaque_auth_token(block::get_block_height(), &encode_auth_token_node(&intent));
        let mut auth_tokens = AuthHandleBuf::new();
        signed
            .collect_auth_handles(&mut auth_tokens)
            .or_throw(AccountError::CallFaulted);
        invoke_call(target, entrypoint, gas_limit, &[], &auth_tokens)
    }
}

/// Return the child's bytes, re-raise its abort, or map a fault to `CallFaulted`.
fn invoke_call(
    target: &ContractAddress,
    entrypoint: ContractEntrypointID,
    gas_limit: u64,
    calldata: &[u8],
    auth_tokens: &AuthHandleBuf,
) -> BytesM {
    let mut return_buf = ReturnBuf::new();
    let mut returned_tokens = AuthHandleBuf::new();
    match contract_call(
        target,
        entrypoint,
        gas_limit,
        calldata,
        auth_tokens,
        InvokeFlagSet::default(),
        &mut return_buf,
        &mut returned_tokens,
    ) {
        Ok(CallOutcome::Return) => BytesM(return_buf.as_slice().to_vec()),
        Ok(CallOutcome::Abort) => contract_abort(return_buf.as_slice()),
        Err(_) => throw(AccountError::CallFaulted),
    }
}
