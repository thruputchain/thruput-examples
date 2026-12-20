//! What a sponsor and a hunter each write for a tripwire: a harness, and an exploit.

use thruput_sdk::*;

/// The most contracts a system under test can have.
pub const MAX_PARTS: usize = 4;

/// Fresh copies of the system's contracts, deployed for one claim, in the order of the tripwire's
/// [`system`](crate::TripwireClient::system).
pub type System = heapless::Vec<ContractAddress, MAX_PARTS>;

/// What a harness may throw.
#[contract_exception]
pub enum HarnessError {
    /// Only the tripwire that set the harness up may call it.
    NotTripwire = 1,
    AlreadySetUp = 2,
    /// The system is not the one the harness was written for.
    WrongSystem = 3,
}

/// What a sponsor writes: it sets up a fresh copy of the system, and then says whether what the
/// bounty protects still holds.
///
/// The tripwire deploys a new harness for every claim, so a harness keeps no state between claims.
/// It must take calls only from the tripwire that deployed it: the exploit runs between `setup`
/// and `holds`, and can call anything, the harness included.
#[contract(client = HarnessClient, throws = HarnessError)]
pub trait Harness {
    /// Set the system up: give it a state worth protecting, and give the attacker what any user
    /// could have. Called once, before the exploit runs.
    #[contract(effect = "stateChanging")]
    fn setup(&mut self, system: &System, attacker: &ContractAddress);

    /// Whether what the bounty protects still holds. Called once, after the exploit ran, with the
    /// gas the tripwire's terms give it.
    ///
    /// Only `false` trips the tripwire. A check that throws, faults or runs out of gas trips
    /// nothing, so a harness that wants a failure to count must catch it and return `false`.
    #[contract(effect = "stateChanging")]
    fn holds(&mut self) -> bool;
}

/// What a hunter writes: an attack on a fresh copy of the system.
///
/// The hunter attaches its code to the transaction that claims with it, so the code reaches the
/// chain only when the claim lands. The tripwire deploys it, and the harness gives it what any user
/// could have.
#[contract(client = ExploitClient)]
pub trait Exploit {
    /// Attack the copy of the system. Called once, after the harness's setup.
    #[contract(effect = "stateChanging")]
    fn run(&mut self, system: &System);
}
