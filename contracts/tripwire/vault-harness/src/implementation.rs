use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::Value;
use thruput_sdk::*;
use tripwire::{Harness, HarnessError, System};
use tripwire_vault::{Config, VaultClient};

/// What the depositor whose money the property protects puts in. The harness is that depositor.
pub const DEPOSIT: i128 = 1_000;

/// What the attacker starts with: ten times the deposit. Borrowing that much for the length of
/// one transaction costs little.
pub const STAKE: i128 = 10 * DEPOSIT;

/// What the depositor may lose to rounding: shares are bought and redeemed rounding down.
pub const ROUNDING: i128 = 1;

/// The gas a tripwire's terms should give this harness's check: about twice what the costlier
/// check takes in the RV32 guest. See `tripwire/tests/test_rv32.rs`.
pub const CHECK_GAS: u64 = 600_000;

/// The copy of the system this harness set up, and the tripwire that asked it to.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Setup {
    pub tripwire: ContractAddress,
    pub vault: Address<VaultClient>,
    pub token: Address<ERC20Client>,
}

/// The sponsor's harness for `tripwire-vault`.
///
/// The system is the vault's code and the token's, in that order. The harness protects one
/// property: a depositor gets back what they put in, less [`ROUNDING`]. It sets up an empty vault,
/// as one is when it is deployed, and gives the attacker [`STAKE`]. After the exploit, it deposits
/// [`DEPOSIT`] and redeems the shares it bought.
#[thruput_sdk::storage]
pub struct VaultHarness {
    setup: Value<Setup>,
}

impl VaultHarness {
    // The setup, for the tripwire that made it, and nobody else: the exploit can call this harness
    // too.
    fn load(&self) -> Setup {
        let setup = self
            .setup
            .try_get()
            .none_if_missing()
            .or_throw(HarnessError::NotTripwire);
        ensure(get_caller() == setup.tripwire, HarnessError::NotTripwire);
        setup
    }
}

#[contract]
impl Harness for VaultHarness {
    /// A fresh vault of a fresh token, empty. The attacker holds [`STAKE`] of the token, and the
    /// harness [`DEPOSIT`].
    fn setup(&mut self, system: &System, attacker: &ContractAddress) {
        ensure(
            self.setup.try_get().none_if_missing().is_none(),
            HarnessError::AlreadySetUp,
        );
        let [vault, token] = system.as_slice() else {
            throw(HarnessError::WrongSystem)
        };
        let (vault, token) = (Address::<VaultClient>::new(*vault), Address::new(*token));
        let me = get_current_address();
        let erc20: ERC20Client = token.client();
        erc20.initialize(&me);
        erc20.mint(attacker, STAKE);
        erc20.mint(&me, DEPOSIT);
        // No guard. The copy is not what the tripwire protects, and while the tripwire runs the
        // claim, the runtime would refuse the copy's calls to it.
        vault.client().initialize(Config { token, guard: None });
        self.setup.set(&Setup {
            tripwire: get_caller(),
            vault,
            token,
        });
    }

    /// Whether a depositor who comes after the attacker gets back what they put in.
    fn holds(&mut self) -> bool {
        let setup = self.load();
        let me = get_current_address();
        let erc20: ERC20Client = setup.token.client();
        let vault: VaultClient = setup.vault.client();
        let before = erc20.get_balance_of(&me);
        erc20.adjust_allowance(setup.vault.address(), DEPOSIT);

        // A vault that refuses the deposit has taken nothing.
        let Ok(shares) = vault.map_exceptions(|_| ()).try_deposit(DEPOSIT) else {
            return true;
        };
        // One that takes it must give it back. A deposit that bought no shares cannot be
        // redeemed, and has lost everything.
        if vault.map_exceptions(|_| ()).try_redeem(shares).is_err() {
            return false;
        }
        erc20.get_balance_of(&me) >= before - ROUNDING
    }
}
