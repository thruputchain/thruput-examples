//! A world to test against, natively or as the RV32 artifact, with players who hold native
//! tokens and have granted it an allowance.

#![allow(dead_code)]

use orbit::physics::{self, Body, MAX_SATELLITES};
use orbit::*;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

/// The native tokens each player starts with.
pub const NATIVE: i128 = 1_000_000_000_000;

pub const LAUNCH_FEE: i128 = 1_000_000_000;
pub const PUSH_PRICE: i128 = 1_000;

pub const TICK: u64 = 10;

pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

/// A satellite at `(r, 0)` on a circular orbit, going anticlockwise.
pub fn circular(r: i64) -> Body {
    Body {
        x: r,
        y: 0,
        vx: 0,
        vy: physics::circular_speed(r),
    }
}

/// The `i`th of a ring of circular orbits, each 2^23 further out than the last, which never come
/// near each other.
pub fn ring(i: usize) -> Body {
    circular(LAUNCH_MIN + (i as i64) * (1 << 23))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Free,
    Priced,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Native,
    Rv32,
}

pub struct Fixture {
    pub env: TestEnvironmentHandle,
    _code: Option<MockContract>,
    pub orbit: ContractAddress,
    pub prices: Prices,
    /// The world's native balance just after it started.
    pub started_with: i128,
}

fn artifact() -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput/orbit.rv32a")
}

impl Fixture {
    pub fn new(players: &[&str]) -> Self {
        Self::with(Storage::Free, Code::Native, players)
    }

    pub fn with(storage: Storage, code: Code, players: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        for who in
            players
                .iter()
                .map(|p| addr(p))
                .chain([founder, addr("viewer"), ADDRESS_NATIVE_TOKEN])
        {
            env.setup_grant_storage_tokens(&who, NATIVE as i64);
        }
        let prices = match storage {
            Storage::Free => Prices {
                item: 0,
                per_byte: 0,
                queue_entry: 0,
            },
            Storage::Priced => {
                let model = env.get_current_cost_model().as_xdr();
                Prices {
                    item: model.base_data_item_cost,
                    per_byte: model.bytestring_cost_per_byte,
                    queue_entry: model.rcq_cost_per_entry,
                }
            }
        };
        let (hash, mock) = match code {
            Code::Native => {
                let mock = register_mock_contract(&env);
                (*mock.as_hash(), Some(mock))
            }
            Code::Rv32 => (
                env.setup_create_contract(&load_rv32_contract(artifact())),
                None,
            ),
        };

        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let terms = Terms {
            tick: TimeSpan::from_secs(TICK),
            launch_fee: LAUNCH_FEE,
            push_price: PUSH_PRICE,
            prices,
        };
        let mut orbit = founder;
        // Deploy and start the world in one transaction, so nobody can start it first.
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                orbit = deploy_contract(&sha256_static!("orbit"), &hash);
                // For the deployment and what `initialize` stores, with room to spare.
                ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&orbit, NATIVE / 100);
                OrbitClient::new(&orbit).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in players {
            env.transact(|tx| {
                tx.call(&addr(who)).run(move || {
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&orbit, NATIVE / 2)
                })
            })
            .assert_success();
        }
        env.advance_block();

        let mut f = Self {
            env,
            _code: mock,
            orbit,
            prices,
            started_with: 0,
        };
        f.started_with = f.native(&orbit);
        f
    }

    /// Move to the next block, a second on, where the last block's writes can be read.
    pub fn next(&self) {
        self.env.advance_block();
    }

    /// Move to `secs` seconds into tick `tick`.
    pub fn at(&self, tick: u64, secs: u64) {
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(tick * TICK + secs));
    }

    /// Run `f` against the world as `caller`, in the current block, and require it to succeed.
    pub fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(OrbitClient) -> R,
    ) -> TransactResult {
        let orbit = self.orbit;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(OrbitClient::new(&orbit))))
        });
        result.assert_success();
        result
    }

    /// Run `f` as `caller` in the current block without committing it: several of these execute
    /// before any commits, which is how a test puts them in one block.
    pub fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(OrbitClient) + 'static,
    ) -> MockTransactionHandler {
        let orbit = self.orbit;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(OrbitClient::new(&orbit))))
            .assert_success();
        tx
    }

    /// Require a call as `caller` to throw `error`.
    pub fn refused(
        &self,
        caller: &str,
        error: OrbitError,
        f: impl FnOnce(OrbitClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<OrbitError>(), Some(error));
        });
    }

    /// Run `f` as `caller`, require it to succeed, and return the gas it spent.
    pub fn gas(&self, caller: &str, f: impl FnOnce(OrbitClient)) -> u64 {
        let orbit = self.orbit;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller)).run(AssertUnwindSafe(|| {
                let before = stats::gas_remaining();
                f(OrbitClient::new(&orbit));
                before - stats::gas_remaining()
            }))
        });
        result.assert_success();
        result.assert_return_as()
    }

    pub fn launch(&self, who: &str, body: Body) -> u64 {
        self.call(who, move |c| c.launch(body)).assert_return_as()
    }

    pub fn push(&self, who: &str, slot: u32, id: u32, dx: i32, dy: i32) -> u64 {
        self.call(who, move |c| c.push(slot, id, dx, dy))
            .assert_return_as()
    }

    pub fn crank(&self, who: &str) -> u64 {
        self.call(who, |c| c.crank()).assert_return_as()
    }

    pub fn claim(&self, who: &str) -> i128 {
        self.call(who, |c| c.claim()).assert_return_as()
    }

    pub fn world(&self) -> World {
        self.call("viewer", |c| c.world()).assert_return_as()
    }

    pub fn satellite(&self, slot: u32) -> Satellite {
        self.call("viewer", move |c| c.satellite(slot))
            .assert_return_as()
    }

    /// Every slot's satellite, an empty slot as `None`.
    pub fn sky(&self) -> [Option<Satellite>; MAX_SATELLITES] {
        core::array::from_fn(|slot| {
            let s = self.satellite(slot as u32);
            (s.id != 0).then_some(s)
        })
    }

    pub fn pending_pushes(&self, slot: u32, tick: u64) -> Pending {
        self.call("viewer", move |c| c.pending(slot, tick))
            .assert_return_as()
    }

    pub fn pot(&self) -> i128 {
        self.call("viewer", |c| c.pot()).assert_return_as()
    }

    pub fn seats(&self) -> i128 {
        self.call("viewer", |c| c.seats()).assert_return_as()
    }

    pub fn earnings(&self, who: &str) -> i128 {
        let who = addr(who);
        self.call("viewer", move |c| c.earnings(&who))
            .assert_return_as()
    }

    pub fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        let r = self.env.transact(|tx| {
            tx.call(&addr("viewer"))
                .run(move || ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder))
        });
        r.assert_success();
        r.assert_return_as::<i128>()
    }
}

/// Commit transactions built with [`Fixture::pending`], in order.
pub fn commit_all(txs: Vec<MockTransactionHandler>) -> Vec<TryCommitResult> {
    let mut txs = txs;
    let results = txs
        .iter_mut()
        .map(|tx| tx.try_commit_transaction())
        .collect();
    drop(txs);
    results
}

pub fn admitted(results: &[TryCommitResult]) -> usize {
    results
        .iter()
        .filter(|r| **r == TryCommitResult::Ok)
        .count()
}

/// The sky after `ticks` more ticks with nothing pushed, by the physics alone.
pub fn expected(sky: [Option<Body>; MAX_SATELLITES], ticks: u64) -> [Option<Body>; MAX_SATELLITES] {
    let mut sky = sky;
    for _ in 0..ticks {
        physics::advance(&mut sky, |_, _, _| {});
    }
    sky
}

/// A full sky of 32 satellites on the ring: each player in turn launches one in tick `tick`, all
/// in one block, and they are cranked into place in the next tick.
pub fn fill(f: &Fixture, players: &[&str], tick: u64) {
    f.at(tick, 0);
    let launches = (0..MAX_SATELLITES)
        .map(|i| {
            f.pending(players[i % players.len()], move |c| {
                c.launch(ring(i));
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(launches)), MAX_SATELLITES);
    f.at(tick + 1, 0);
    assert_eq!(f.crank(players[0]), tick + 1);
    f.next();
    assert_eq!(f.world().live, MAX_SATELLITES as u32);
}
