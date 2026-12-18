//! A draw for the tests to drive: the contract, its members, and a frozen clock.

use super::Member;
use curve25519_dalek::scalar::Scalar;
use secret_santa::*;
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

pub const BOND: u64 = 100;
pub const FUNDS: i64 = 1_000;
pub const WINDOW: TimeSpan = TimeSpan::from_hours(1);

pub struct Draw {
    pub env: TestEnvironmentHandle,
    pub santa: Address<SecretSantaClient>,
    pub members: Vec<Member>,
}

impl Draw {
    /// A draw on the contract compiled natively.
    pub fn native(names: &[&str]) -> Self {
        let env = TestEnvironment::no_cost();
        let code = ContractHash::of_mock(&register_mock_contract(&env));
        Self::new(env, code, names)
    }

    /// A draw on the RV32 artifact `thruput build` made: what runs on chain, metered as it is.
    pub fn rv32(names: &[&str]) -> Self {
        let env = TestEnvironment::no_cost();
        let workspace = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
        let artifact = workspace.join(target).join("thruput/secret_santa.rv32a");
        let code = ContractHash::new(env.setup_create_contract(&load_rv32_contract(artifact)));
        Self::new(env, code, names)
    }

    /// Deploy a draw inviting `names`, give each some native tokens, and let the draw take the
    /// bond. Returns in the joining phase, with time frozen.
    fn new(
        env: TestEnvironmentHandle,
        code: ContractHash<SecretSantaClient>,
        names: &[&str],
    ) -> Self {
        env.set_block_time_step(Some(TimeSpan::ZERO));
        let members: Vec<Member> = names.iter().map(|name| Member::new(name)).collect();
        let invitees: Vec<ContractAddress> = members.iter().map(|member| member.account).collect();
        let invitees = Invitees::try_from(invitees).unwrap();

        let mut santa = Address::<SecretSantaClient>::default();
        env.transact(|tx| {
            tx.call(&ContractAddress::named("organizer"))
                .run(AssertUnwindSafe(|| {
                    santa = code.deploy(&DeployNonce::new(sha256_static!("santa")));
                    santa.client().initialize(invitees, BOND, WINDOW);
                }))
        })
        .assert_success();
        for member in &members {
            env.setup_grant_storage_tokens(&member.account, FUNDS);
            env.transact(|tx| {
                tx.call(&member.account).run(|| {
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                        .adjust_allowance(&santa, i128::from(BOND));
                })
            })
            .assert_success();
        }
        env.advance_block();
        Self {
            env,
            santa,
            members,
        }
    }

    /// Run `f` as `caller`, in the open block.
    pub fn call(
        &self,
        caller: &ContractAddress,
        f: impl FnOnce(SecretSantaClient),
    ) -> TransactResult {
        self.env.transact(|tx| {
            tx.call(caller)
                .run(AssertUnwindSafe(|| f(self.santa.client())))
        })
    }

    /// What `f`, run as `caller` in a transaction of its own that must succeed, costs in gas.
    pub fn cost(&self, caller: &ContractAddress, f: impl FnOnce(SecretSantaClient)) -> u64 {
        let mut gas = 0;
        self.env
            .transact(|tx| {
                tx.call(caller).run(AssertUnwindSafe(|| {
                    let before = stats::gas_remaining();
                    f(self.santa.client());
                    gas = before - stats::gas_remaining();
                }))
            })
            .assert_success();
        gas
    }

    /// Read from the draw, as a bystander.
    pub fn view<R>(&self, f: impl FnOnce(SecretSantaClient) -> R) -> R {
        let mut out = None;
        self.call(&ContractAddress::named("bystander"), |c| out = Some(f(c)))
            .assert_success();
        out.unwrap()
    }

    pub fn address(&self) -> ContractAddress {
        *self.santa.address()
    }

    pub fn phase(&self) -> Phase {
        self.view(|c| c.phase())
    }

    pub fn run(&self) -> Run {
        self.view(|c| c.run())
    }

    /// Open a block `windows` windows after the current run started.
    pub fn enter(&self, windows: u64) {
        self.env
            .advance_block_at(self.run().start + WINDOW * windows);
    }

    pub fn balance(&self, account: &ContractAddress) -> i128 {
        self.view(|_| ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(account))
    }

    /// Every member in `who` joins, in one block.
    pub fn join(&self, who: &[usize]) {
        for &i in who {
            self.call(&self.members[i].account, |c| c.join())
                .assert_success();
        }
        self.env.advance_block();
    }

    /// Every member in `who` posts keys, in one block.
    pub fn post_keys(&self, who: &[usize]) {
        let run = self.run().number;
        for &i in who {
            let keys = self.members[i].keys(&self.address(), run);
            self.call(&self.members[i].account, |c| c.post_keys(keys))
                .assert_success();
        }
        self.env.advance_block();
    }

    /// Every member in `who` mixes, in one block, each with what `post` makes of their post.
    pub fn mix(&self, who: &[usize], post: impl Fn(usize, Scalars) -> Scalars) {
        let members = self.view(|c| c.members());
        let run = self.run().number;
        for &i in who {
            let account = self.members[i].account;
            let seat = self.view(|c| c.seat_of(account)).unwrap();
            let values = post(
                i,
                self.members[i].post(&self.address(), run, seat, &members),
            );
            self.call(&self.members[i].account, |c| c.mix(values))
                .assert_success();
        }
        self.env.advance_block();
    }

    /// The pseudonyms the run's sums solve to, as anyone can compute them.
    pub fn solve(&self) -> Option<Points> {
        let sums: Vec<_> = self
            .view(|c| c.sums())
            .iter()
            .map(|sum| Scalar::from_canonical_bytes(*sum).unwrap())
            .collect();
        let solution: Vec<Point> = dcnet::solve(&sums)?
            .iter()
            .map(|message| message.to_bytes())
            .collect();
        Some(Points::try_from(solution).unwrap())
    }

    /// Whether the run's sums leave one of `who` off: they solve to no circle at all, or to one
    /// without that member's pseudonym. Sums that are not every member's honest posts solve to
    /// nothing, except about one time in `n!`, when they solve to made-up pseudonyms; for a run of
    /// four, that is one in 24, so a test cannot count on "nothing". Either way, nobody left off
    /// accepts the circle.
    pub fn spoiled(&self, who: &[usize]) -> bool {
        match self.solve() {
            None => true,
            Some(circle) => who
                .iter()
                .any(|&i| !circle.contains(&self.members[i].pseudonym)),
        }
    }

    pub fn decode(&self) {
        let pseudonyms = self.solve().expect("the sums solve");
        self.call(&ContractAddress::named("bystander"), |c| {
            c.decode(pseudonyms)
        })
        .assert_success();
        self.env.advance_block();
    }

    /// Every member in `who` finds their pseudonym on the decoded circle, and accepts it, in one
    /// block.
    pub fn accept(&self, who: &[usize]) {
        let circle = self.view(|c| c.circle()).to_vec();
        for &i in who {
            assert!(self.members[i].accepts(&circle), "on the circle");
            self.call(&self.members[i].account, |c| c.accept())
                .assert_success();
        }
        self.env.advance_block();
    }

    /// Every member in `who` reveals their secrets, and each opens, in one block.
    pub fn reveal(&self, who: &[usize]) {
        for &i in who {
            let (secret, pseudonym, salt) = self.members[i].reveal();
            self.call(&self.members[i].account, |c| {
                c.reveal(secret, pseudonym, salt)
            })
            .assert_success();
        }
        self.env.advance_block();
    }

    /// A bystander restarts the stalled run.
    pub fn restart(&self) {
        self.call(&ContractAddress::named("anyone"), |c| c.restart())
            .assert_success();
        self.env.advance_block();
    }
}

/// The contract error a refused call threw.
pub fn thrown<T: core::fmt::Debug, E: MatchExn + core::fmt::Debug>(
    result: Result<T, E>,
) -> Option<SantaError> {
    result.unwrap_err().try_as()
}
