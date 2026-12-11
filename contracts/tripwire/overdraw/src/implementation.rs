use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;
use tripwire::{Exploit, System};
use tripwire_vault::VaultClient;

/// An exploit of `tripwire-vault` that fails. It deposits, tries to redeem a share more than it
/// bought, which the vault refuses, and then redeems what it bought.
///
/// It leaves the vault as it found it, so the harness's property holds, and a claim with it trips
/// nothing.
#[thruput_sdk::storage]
pub struct Overdraw {}

#[contract]
impl Exploit for Overdraw {
    fn run(&mut self, system: &System) {
        let (vault, token) = (VaultClient::new(&system[0]), ERC20Client::new(&system[1]));
        let stake = token.get_balance_of(&get_current_address());

        token.adjust_allowance(&system[0], stake);
        let shares = vault.deposit(stake);
        let overdrawn = vault.map_exceptions(|_| ()).try_redeem(shares + 1);
        assert!(overdrawn.is_err(), "the vault redeemed shares nobody had");
        vault.redeem(shares);
    }
}
