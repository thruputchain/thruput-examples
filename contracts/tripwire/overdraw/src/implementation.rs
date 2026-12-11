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
        let (vault, token) = (system[0], system[1]);
        let (client, erc20) = (VaultClient::new(&vault), ERC20Client::new(&token));
        let stake = erc20.get_balance_of(&get_current_address());

        erc20.adjust_allowance(&vault, stake);
        let shares = client.deposit(stake);
        let overdrawn = client.map_exceptions(|_| ()).try_redeem(shares + 1);
        assert!(overdrawn.is_err(), "the vault redeemed shares nobody had");
        client.redeem(shares);
    }
}
