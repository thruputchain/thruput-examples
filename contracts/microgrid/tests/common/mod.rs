//! A grid to test against, natively or as the RV32 artifact, with meters that hold native tokens
//! and have granted it an allowance.

#![allow(dead_code)]

use microgrid::flow::Line;
use microgrid::*;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

/// The native tokens each meter starts with.
pub const NATIVE: i128 = 1_000_000_000_000;

/// An hour: the tests' delivery period.
pub const HOUR: u64 = 3_600;

/// The tests' network charge: a native token per watt-hour on each line.
pub const TARIFF: u64 = 1;

/// The period the tests trade in. It starts an hour after period 0, which starts at [`start`].
pub const NEXT: u64 = 1;

pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

pub fn line(from: u32, to: u32, susceptance: u32, limit: u64) -> Line {
    Line {
        from,
        to,
        susceptance,
        limit,
    }
}

pub fn terms(buses: u32, lines: Vec<Line>) -> Terms {
    Terms {
        buses,
        lines: VecM(lines),
        period_secs: HOUR,
        origin: start(),
        tariff: TARIFF,
    }
}

/// Four buses in a ring of equal lines: 0-1 (line 0), 1-2 (line 1), 2-3 (line 2) and 3-0
/// (line 3), limited to `limits` watts. Of a watt sent from bus 1 to its neighbour, bus 2, three
/// quarters take line 1, and a quarter goes the long way round, against the direction of the
/// other three. Quarters are exact in binary, so the shift factors are too.
pub fn ring(limits: [u64; 4]) -> Terms {
    terms(
        4,
        vec![
            line(0, 1, 1, limits[0]),
            line(1, 2, 1, limits[1]),
            line(2, 3, 1, limits[2]),
            line(3, 0, 1, limits[3]),
        ],
    )
}

/// Three buses in a triangle of equal lines: 0-1 (line 0), 1-2 (line 1) and 0-2 (line 2), each
/// limited to `limit` watts. Of a watt sent from bus 1 to bus 2, two thirds take line 1, and a
/// third goes round by bus 0.
pub fn triangle(limit: u64) -> Terms {
    terms(
        3,
        vec![
            line(0, 1, 1, limit),
            line(1, 2, 1, limit),
            line(0, 2, 1, limit),
        ],
    )
}

/// The largest grid: 16 buses, each joined to the next and to the one five on, for 32 lines,
/// with susceptances from 1 to the maximum. Every line carries a share of most transfers.
pub fn largest() -> Terms {
    let mut lines = Vec::new();
    for bus in 0..16u32 {
        lines.push(line(bus, (bus + 1) % 16, 1 + bus * 4_000, 1 << 30));
        lines.push(line(
            bus,
            (bus + 5) % 16,
            flow::MAX_SUSCEPTANCE - bus,
            1 << 30,
        ));
    }
    terms(16, lines)
}

/// Run `f` in a transaction, and return what it returns. The shift factors' elimination uses the
/// runtime's 256-bit multiply-and-divide, which runs only inside a transaction.
pub fn in_transaction<R>(f: impl FnOnce() -> R) -> R {
    let env = TestEnvironment::no_cost();
    let mut out = None;
    env.transact(|tx| {
        tx.call(&addr("test"))
            .run(AssertUnwindSafe(|| out = Some(f())))
    })
    .assert_success();
    out.unwrap()
}

/// The shift factors of every bus of the grid `terms` describe.
pub fn shift_factors(terms: &Terms) -> Vec<flow::Column> {
    in_transaction(|| flow::shift_factors(terms.buses, &terms.lines).unwrap())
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
    /// The contract's code, to deploy more grids from.
    pub hash: SHA256Hash,
    pub grid: ContractAddress,
    pub operator: ContractAddress,
}

fn artifact() -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput/microgrid.rv32a")
}

impl Fixture {
    /// A grid built from `terms`, with a meter at the bus each `(name, bus)` names.
    pub fn new(terms: Terms, meters: &[(&str, u32)]) -> Self {
        Self::with(Storage::Free, Code::Native, terms, meters)
    }

    pub fn with(storage: Storage, code: Code, terms: Terms, meters: &[(&str, u32)]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let operator = addr("operator");
        for who in meters.iter().map(|(name, _)| addr(name)).chain([
            operator,
            addr("viewer"),
            addr("stranger"),
            ADDRESS_NATIVE_TOKEN,
        ]) {
            env.setup_grant_storage_tokens(&who, NATIVE as i64);
        }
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

        env.advance_block_at(start() + TimeSpan::from_secs(10));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut grid = operator;
        // Deploy and build the grid in one transaction, so nobody else can build it first.
        env.transact(|tx| {
            tx.call(&operator).run(AssertUnwindSafe(|| {
                grid = deploy_contract(&sha256_static!("microgrid"), &hash);
                // For what the operator's calls and the sellers' offers store, with room to spare.
                ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&grid, NATIVE / 100);
                MicrogridClient::new(&grid).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        let f = Self {
            env,
            _code: mock,
            hash,
            grid,
            operator,
        };
        for (name, bus) in meters {
            let meter = addr(name);
            f.call("operator", move |c| c.register(&meter, *bus));
            f.call(name, move |_| {
                ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&grid, NATIVE / 2)
            });
        }
        f.next();
        f
    }

    /// Move to the next block, a second on, where the last block's writes can be read.
    pub fn next(&self) {
        self.env.advance_block();
    }

    /// Move to `secs` seconds after period 0 starts.
    pub fn at(&self, secs: u64) {
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(secs));
    }

    /// Run `f` against the grid as `caller`, in the current block, and require it to succeed.
    pub fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(MicrogridClient) -> R,
    ) -> TransactResult {
        let grid = self.grid;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(MicrogridClient::new(&grid))))
        });
        result.assert_success();
        result
    }

    /// Run `f` as `caller` in the current block without committing it: several of these execute
    /// before any commits, which is how a test puts them in one block.
    pub fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(MicrogridClient) + 'static,
    ) -> MockTransactionHandler {
        let grid = self.grid;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(MicrogridClient::new(&grid))))
            .assert_success();
        tx
    }

    /// Like [`Fixture::pending`], but `None` if the call throws when it runs: the contract
    /// refused it before the runtime saw it.
    pub fn attempt(
        &self,
        caller: &str,
        f: impl FnOnce(MicrogridClient) + 'static,
    ) -> Option<MockTransactionHandler> {
        let grid = self.grid;
        let mut tx = self.env.transaction().build();
        let ran = tx
            .call(&addr(caller))
            .run(AssertUnwindSafe(move || f(MicrogridClient::new(&grid))))
            .is_success();
        ran.then_some(tx)
    }

    /// Require a call as `caller` to throw `error`.
    pub fn refused(
        &self,
        caller: &str,
        error: MicrogridError,
        f: impl FnOnce(MicrogridClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<MicrogridError>(), Some(error));
        });
    }

    /// Run `f` as `caller`, require it to succeed, and return the gas it spent.
    pub fn gas(&self, caller: &str, f: impl FnOnce(MicrogridClient)) -> u64 {
        let grid = self.grid;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller)).run(AssertUnwindSafe(|| {
                let before = stats::gas_remaining();
                f(MicrogridClient::new(&grid));
                before - stats::gas_remaining()
            }))
        });
        result.assert_success();
        result.assert_return_as()
    }

    /// Open `period`, and move to the next block, where it can be traded in.
    pub fn open(&self, period: u64) {
        self.call("operator", move |c| c.open(period));
        self.next();
    }

    pub fn offer(&self, seller: &str, period: u64, price: u64, watts: u64) {
        self.call(seller, move |c| c.offer(period, price, watts));
    }

    pub fn buy(&self, buyer: &str, period: u64, seller: &str, watts: u64, max_price: u64) -> Cost {
        let seller = addr(seller);
        self.call(buyer, move |c| c.buy(period, &seller, watts, max_price))
            .assert_return_as()
    }

    pub fn line(&self, period: u64, line: u32) -> LineState {
        self.call("viewer", move |c| c.line(period, line))
            .assert_return_as()
    }

    pub fn offer_of(&self, seller: &str, period: u64) -> Offer {
        let seller = addr(seller);
        self.call("viewer", move |c| c.offer_of(&seller, period))
            .assert_return_as()
    }

    pub fn is_open(&self, period: u64) -> bool {
        self.call("viewer", move |c| c.is_open(period))
            .assert_return_as()
    }

    pub fn shift(&self, bus: u32) -> flow::Column {
        self.call("viewer", move |c| c.shift(bus))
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
