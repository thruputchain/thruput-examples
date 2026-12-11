use canary::CanaryClient;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::Value;
use thruput_sdk::sys::{SyscallErrorCode, SyscallNo};
use thruput_sdk::*;

/// The Ed25519 key's slot.
pub const CLASSICAL_SLOT: u32 = 0;

/// The Ed25519 key's weight: enough for the chain to admit a transaction, and enough to pay, until
/// the canary says a curve of the account's chosen size has fallen.
pub const CLASSICAL_WEIGHT: u32 = 1;

/// The ML-DSA-65 key's slot.
pub const POST_QUANTUM_SLOT: u32 = 1;

/// The ML-DSA-65 key's weight. Only a transaction it signs can claim this much.
pub const POST_QUANTUM_WEIGHT: u32 = 2;

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Config {
    pub canary: Address<CanaryClient>,
    /// The account stops trusting its Ed25519 key once a rung of at least this many bits has
    /// fallen.
    pub trigger_bits: u32,
    /// Whether the Ed25519 key is gone from the account's signers.
    pub retired: bool,
}

#[contract_exception]
pub enum AccountError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The post-quantum key is not an ML-DSA-65 key.
    NotPostQuantum = 3,
    /// Called from another contract's frame. The chain checks a transaction's signatures against
    /// the address it invokes, so only a root invocation says anything about this account's
    /// signers.
    NotRootInvocation = 4,
    /// The transaction claims less weight than the operation needs.
    InsufficientWeight = 5,
    /// The canary says a curve of the trigger's size has fallen, so the Ed25519 key's signature no
    /// longer counts.
    ClassicalDistrusted = 6,
    /// No rung of the trigger's size has fallen.
    NotBreached = 7,
    /// The Ed25519 key is gone already.
    AlreadyRetired = 8,
}

/// The account removed its Ed25519 key.
#[derive(Event, Clone, Debug)]
pub struct Retired {
    #[topic]
    pub canary: ContractAddress,
    pub trigger_bits: u32,
}

/// An account with two keys: an Ed25519 key for every day, and an ML-DSA-65 key that a quantum
/// computer cannot forge, to fall back on.
///
/// Either key's signature lets the chain admit a transaction for the account. The account then
/// asks its canary, for anything the Ed25519 key alone signed, whether a curve of its chosen size
/// has fallen, and refuses if one has. Once one has, anyone may remove the Ed25519 key, after
/// which the chain no longer admits its transactions at all.
///
/// The chain admits a transaction when its signers' weights reach the weight its auth claim asks
/// for, and the account reads that claim. The Ed25519 key has weight 1 and the ML-DSA-65 key 2,
/// so a claim of 2 means the post-quantum key signed it.
#[thruput_sdk::storage]
pub struct CanaryAccount {
    config: Value<Config>,
}

impl CanaryAccount {
    fn load(&self) -> Config {
        self.config
            .try_get()
            .none_if_missing()
            .or_throw(AccountError::NotInitialized)
    }

    // Refuse unless this frame is the transaction's root invocation.
    fn require_root_invocation() {
        let mut sender = ContractAddress::from([0u8; 32]);
        match sys::raw_GetMsgSender(&mut sender) {
            Err(e) if e == SyscallErrorCode::kSyscallErrorCodeIsRootTransaction.into() => {}
            _ => throw(AccountError::NotRootInvocation),
        }
    }

    // The weight the transaction's auth claim asks for, which its signers reached.
    fn claimed_weight() -> u32 {
        Self::require_root_invocation();
        match get_auth_claim() {
            Ok(AuthClaim::kSourceAddressAuthData {
                source_address_claim,
            }) => source_address_claim.required_weight,
            _ => 0,
        }
    }

    fn breached(config: &Config) -> bool {
        config.canary.client().breached(config.trigger_bits)
    }
}

#[contract(throws(AccountError, thruput_erc20_if::ERC20Error), emits(Retired))]
impl CanaryAccount {
    /// Register `classical` and `post_quantum`, which must be an ML-DSA-65 key, as the account's
    /// signers, and watch `canary` for a fall of at least `trigger_bits` bits. Call it in the
    /// transaction that deploys the account.
    pub fn initialize(
        &mut self,
        canary: Address<CanaryClient>,
        trigger_bits: u32,
        classical: Ed25519PublicKey,
        post_quantum: PublicKey,
    ) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            AccountError::AlreadyInitialized,
        );
        ensure(
            matches!(post_quantum, PublicKey::MlDsa65 { .. }),
            AccountError::NotPostQuantum,
        );
        // The ML-DSA-65 key travels only as calldata, into the chain's registration: encoded, it
        // is over the chain's 1 KiB limit on a stored value.
        let classical = PublicKey::Ed25519 { ed25519: classical };
        add_address_public_key(CLASSICAL_SLOT, classical, CLASSICAL_WEIGHT)
            .or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
        add_address_public_key(POST_QUANTUM_SLOT, post_quantum, POST_QUANTUM_WEIGHT)
            .or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
        set_address_required_weight(CLASSICAL_WEIGHT)
            .or_syscall_throw(SyscallNo::kWriteAddressRequiredWeight);
        self.config.set_exclusive(&Config {
            canary,
            trigger_bits,
            retired: false,
        });
    }

    /// Pay `amount` of `token` to `to`. Either key may sign; but if only the Ed25519 key did, the
    /// canary must not have seen a curve of the trigger's size fall.
    pub fn pay(&self, token: Address<ERC20Client>, to: ContractAddress, amount: i128) {
        let config = self.load();
        let weight = Self::claimed_weight();
        ensure(weight >= CLASSICAL_WEIGHT, AccountError::InsufficientWeight);
        if weight < POST_QUANTUM_WEIGHT {
            ensure(
                !config.retired && !Self::breached(&config),
                AccountError::ClassicalDistrusted,
            );
        }
        token.client().transfer(&to, amount);
    }

    /// Remove the Ed25519 key from the account's signers, once the canary says a curve of the
    /// trigger's size has fallen. Anyone may call it, since it only takes away a key that no
    /// longer protects anything.
    pub fn retire_classical(&mut self) {
        let mut config = self.load();
        ensure(!config.retired, AccountError::AlreadyRetired);
        ensure(Self::breached(&config), AccountError::NotBreached);
        remove_address_public_key(CLASSICAL_SLOT)
            .or_syscall_throw(SyscallNo::kChangePublicKeyRegistration);
        config.retired = true;
        self.config.set(&config);
        log_event(&Retired {
            canary: config.canary.into(),
            trigger_bits: config.trigger_bits,
        });
    }

    pub fn config(&self) -> Config {
        self.load()
    }
}
