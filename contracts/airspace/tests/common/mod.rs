//! A sky to test against, natively or as the RV32 artifact, and what a client does off chain:
//! writing plans, and routing around the flights others have booked.

#![allow(dead_code)]

use airspace::sky::*;
use airspace::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

/// The native tokens each person starts with.
pub const NATIVE: i128 = 1_000_000_000_000;

/// The currency each person starts with.
pub const CASH: i128 = 1_000_000;

/// What a spot costs, in the currency.
pub const PRICE: i128 = 3;

/// A slot: 10 seconds. With 1-second blocks, ten blocks a slot.
pub const SLOT_SECS: u64 = 10;

pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

pub fn cell(x: u32, y: u32, z: u32) -> Cell {
    Cell { x, y, z }
}

pub fn spot(x: u32, y: u32, z: u32, slot: u64) -> Spot {
    Spot {
        cell: cell(x, y, z),
        slot,
    }
}

/// A plan from `(x, y, z)` in slot `depart`, with a move for each letter of `moves`: `E`, `W`,
/// `N`, `S`, `U` and `D`, or `.` to hold.
pub fn plan((x, y, z): (u32, u32, u32), depart: u64, moves: &str) -> Plan {
    let moves = moves
        .chars()
        .map(|c| match c {
            '.' => Move::Hold,
            'E' => Move::East,
            'W' => Move::West,
            'N' => Move::North,
            'S' => Move::South,
            'U' => Move::Up,
            'D' => Move::Down,
            other => panic!("no move {other}"),
        })
        .collect();
    Plan {
        start: cell(x, y, z),
        depart,
        moves: VecM(moves),
    }
}

/// A sky `width` by `depth` by `layers`, with no zones.
pub fn sky(width: u32, depth: u32, layers: u32) -> Sky {
    Sky {
        width,
        depth,
        layers,
        zones: VecM(vec![]),
    }
}

/// Terms for `sky` with room for `capacity`: 10-second slots from [`start`], booked 2 to 60 slots
/// ahead, at [`PRICE`] a spot. The fixture fills in the currency, the treasury and the item fee.
pub fn terms(sky: Sky, capacity: u32) -> Terms {
    Terms {
        sky,
        capacity,
        origin: start(),
        slot: TimeSpan::from_secs(SLOT_SECS),
        lead: 2,
        horizon: 60,
        currency: Address::new(ContractAddress::default()),
        price: PRICE,
        treasury: addr("treasury"),
        item_fee: 0,
    }
}

/////////////////////// Off the chain /////////////////////////////////////////////////////////////

/// The spots that have no room left, as a client works them out from the `Booked` and `Cancelled`
/// events: each booked plan's spots, counted against the capacity.
pub struct Occupancy {
    pub sky: Sky,
    pub capacity: u32,
    held: HashMap<Spot, u32>,
}

impl Occupancy {
    pub fn new(terms: &Terms) -> Self {
        Self {
            sky: terms.sky.clone(),
            capacity: terms.capacity,
            held: HashMap::new(),
        }
    }

    pub fn add(&mut self, plan: &Plan) {
        for spot in self.sky.held(plan).unwrap() {
            *self.held.entry(spot).or_default() += 1;
        }
    }

    pub fn has_room(&self, spot: &Spot) -> bool {
        self.held.get(spot).copied().unwrap_or(0) < self.capacity
    }

    /// The plan that reaches `to` soonest from `from`, departing in slot `depart`, through spots
    /// with room, in at most `max_moves` moves: a breadth-first search over cells and slots, in
    /// which waiting is a move too.
    pub fn route(&self, from: Cell, to: Cell, depart: u64, max_moves: usize) -> Option<Plan> {
        let open = |cell: Cell| self.sky.inside(cell) && !self.sky.restricted(cell);
        if !open(from)
            || !self.has_room(&Spot {
                cell: from,
                slot: depart,
            })
        {
            return None;
        }
        let all = [
            Move::Hold,
            Move::East,
            Move::West,
            Move::North,
            Move::South,
            Move::Up,
            Move::Down,
        ];
        let mut came: HashMap<(Cell, usize), (Cell, Move)> = HashMap::new();
        let mut seen: HashSet<(Cell, usize)> = HashSet::from([(from, 0)]);
        let mut queue = VecDeque::from([(from, 0)]);
        while let Some((at, k)) = queue.pop_front() {
            if at == to {
                let mut moves = Vec::new();
                let mut node = (at, k);
                while node.1 > 0 {
                    let (prev, step) = came[&node];
                    moves.push(step);
                    node = (prev, node.1 - 1);
                }
                moves.reverse();
                return Some(Plan {
                    start: from,
                    depart,
                    moves: VecM(moves),
                });
            }
            if k == max_moves {
                continue;
            }
            let slot = depart + k as u64;
            for step in all {
                let Some(next) = step.from(at).filter(|c| open(*c)) else {
                    continue;
                };
                // The cell it flies to, in this slot and when the next begins.
                let crossing = next == at || self.has_room(&Spot { cell: next, slot });
                if !crossing
                    || !self.has_room(&Spot {
                        cell: next,
                        slot: slot + 1,
                    })
                {
                    continue;
                }
                if seen.insert((next, k + 1)) {
                    came.insert((next, k + 1), (at, step));
                    queue.push_back((next, k + 1));
                }
            }
        }
        None
    }
}

/////////////////////// The fixture ///////////////////////////////////////////////////////////////

// Whether storage is free, as in most of the tests, or priced as the network prices it, with
// every call that stores something paying the item fee.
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

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

pub struct Fixture {
    pub env: TestEnvironmentHandle,
    _codes: Vec<MockContract>,
    /// The sky's code, to deploy more skies from.
    pub code: SHA256Hash,
    pub airspace: ContractAddress,
    pub currency: ContractAddress,
    pub terms: Terms,
}

impl Fixture {
    /// A sky on `terms`, natively and with storage free, where each of `people` holds currency.
    pub fn new(terms: Terms, people: &[&str]) -> Self {
        Self::with(Storage::Free, Code::Native, terms, people)
    }

    /// A sky on `terms`, started at [`start`]. Each of `people` holds currency, and grants the
    /// sky allowances on it and, under priced storage, on the native token for the item fee.
    pub fn with(storage: Storage, code: Code, mut terms: Terms, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        if storage == Storage::Priced {
            // The native token pays for its own balance and allowance rows, like any token.
            for who in people
                .iter()
                .chain([&founder, &terms.treasury, &ADDRESS_NATIVE_TOKEN])
            {
                env.setup_grant_storage_tokens(who, NATIVE as i64);
            }
            let xdr_prices = env.get_current_cost_model().as_xdr();
            terms.item_fee = item_fee_needed(
                xdr_prices.base_data_item_cost,
                xdr_prices.bytestring_cost_per_byte,
            );
        }
        let prices = env.get_current_cost_model();

        let mut codes = Vec::new();
        // The sky's code, and the bytes a deployment of it pays for: none for the native mock.
        let (code_hash, token_hash, code_bytes) = match code {
            Code::Native => {
                let code = register_mock_contract(&env);
                let token = erc20::register_mock_contract(&env);
                let hashes = (*code.as_hash(), *token.as_hash(), None);
                codes.extend([code, token]);
                hashes
            }
            Code::Rv32 => {
                let sky = artifact("airspace.rv32a");
                (
                    env.setup_create_contract(&load_rv32_contract(&sky)),
                    env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a"))),
                    Some(std::fs::metadata(&sky).unwrap().len() as usize),
                )
            }
        };
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the sky starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), &token_hash);
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&founder, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&currency).mint(holder, CASH);
                }
            }))
        })
        .assert_success();
        terms.currency = Address::new(currency);

        // Deploy and start the sky in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut airspace = founder;
        let started = terms.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                airspace = deploy_contract(&sha256_static!("airspace"), &code_hash);
                if storage == Storage::Priced {
                    // For the sky's terms, and a little over: bookings pay for what they store. An
                    // instance of the RV32 artifact pays for its code too, from its own tokens.
                    let terms = encode_xdr(&started).unwrap().len();
                    let cost = prices.bytestring_cost(terms);
                    let code = code_bytes.map_or(0, |bytes| prices.contract_deployment_cost(bytes));
                    native.transfer(&airspace, cost + cost / 10 + code);
                }
                AirspaceClient::new(&airspace).initialize(started);
            }))
        })
        .assert_success();
        env.advance_block();

        let item_fee = terms.item_fee;
        for who in &people {
            let who = *who;
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&airspace, CASH);
                    if item_fee > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&airspace, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: codes,
            code: code_hash,
            airspace,
            currency,
            terms,
        }
    }

    pub fn client(&self) -> AirspaceClient {
        AirspaceClient::new(&self.airspace)
    }

    /// Move to the next block, a second on, where the last block's writes can be read.
    pub fn next(&self) {
        self.env.advance_block();
    }

    /// Move to the first block of slot `slot`.
    pub fn at_slot(&self, slot: u64) {
        self.env
            .advance_block_at(start() + TimeSpan::from_secs(slot * SLOT_SECS));
    }

    /// Run `f` against the sky as `caller`, in the current block, and require it to succeed.
    pub fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(AirspaceClient) -> R,
    ) -> TransactResult {
        let airspace = self.airspace;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(AirspaceClient::new(&airspace))))
        });
        result.assert_success();
        result
    }

    /// Run `f` as `caller` in the current block, without committing it yet: several of these
    /// execute before any commits, which is how a test puts them in one block.
    pub fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(AirspaceClient) + 'static,
    ) -> MockTransactionHandler {
        let airspace = self.airspace;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(AirspaceClient::new(&airspace))))
            .assert_success();
        tx
    }

    /// Require a call as `caller` to throw `error`.
    pub fn refused(
        &self,
        caller: &str,
        error: AirspaceError,
        f: impl FnOnce(AirspaceClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<AirspaceError>(), Some(error));
        });
    }

    pub fn book(&self, operator: &str, plan: Plan) -> FlightId {
        self.call(operator, move |c| c.book(plan))
            .assert_return_as()
    }

    pub fn book_refused(&self, operator: &str, plan: Plan, error: AirspaceError) {
        self.refused(operator, error, move |c| c.try_book(plan).unwrap_err());
    }

    pub fn cancel(&self, operator: &str, id: FlightId) {
        self.call(operator, move |c| c.cancel(id));
    }

    pub fn clear(&self, caller: &str, id: FlightId) -> i128 {
        self.call(caller, move |c| c.clear(id)).assert_return_as()
    }

    pub fn now(&self) -> u64 {
        self.call("viewer", |c| c.now()).assert_return_as()
    }

    pub fn flight(&self, id: FlightId) -> Option<Flight> {
        self.call("viewer", move |c| c.flight(id))
            .assert_return_as()
    }

    pub fn free(&self, spot: Spot) -> Option<u32> {
        self.call("viewer", move |c| c.free(spot))
            .assert_return_as()
    }

    pub fn quote(&self, plan: Plan) -> Quote {
        self.call("viewer", move |c| c.quote(plan))
            .assert_return_as()
    }

    /// The id `operator`'s booking of `plan` gets.
    pub fn id(&self, operator: &str, plan: &Plan) -> FlightId {
        let (airspace, operator, plan) = (self.airspace, addr(operator), plan.clone());
        self.call("viewer", move |_| flight_id(&airspace, &operator, &plan))
            .assert_return_as()
    }

    pub fn cash(&self, holder: &str) -> i128 {
        let (currency, holder) = (self.currency, addr(holder));
        self.call("viewer", move |_| {
            ERC20Client::new(&currency).get_balance_of(&holder)
        })
        .assert_return_as()
    }

    pub fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        self.call("viewer", move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder)
        })
        .assert_return_as()
    }
}

/// Commit transactions built with [`Fixture::pending`], in order.
pub fn commit_all(mut txs: Vec<MockTransactionHandler>) -> Vec<TryCommitResult> {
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
