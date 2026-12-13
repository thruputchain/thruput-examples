//! The pile compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's 64 KiB and under its gas meter, so it measures what starting, pouring and toppling cost
//! at the largest pile. Run it with `thruput test -p sandpile`, after building `sandpile` and
//! `erc20`.

use sandpile::grid::{self, Cells, NO_CELLS};
use sandpile::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

const PRICE: i128 = 1_000;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost. The block advances after it.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, Cost) {
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named(who)).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *Arc::clone(&out).lock().unwrap() = Some((value, used));
        })
    });
    result.assert_success();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    env.advance_block();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

struct Fixture {
    env: TestEnvironmentHandle,
    pile: ContractAddress,
    side: u32,
    // What starting the pile cost.
    started: Cost,
}

impl Fixture {
    // A pile of `side` on the RV32 artifacts, with storage free, and a currency the pourer holds.
    fn new(side: u32) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("sandpile.rv32a")));
        let pourer = ContractAddress::named("pourer");
        let (currency, _) = run(&env, "pourer", || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&pourer);
            ERC20Client::new(&token).mint(&pourer, i128::MAX / 2);
            token
        });
        let (pile, _) = run(&env, "founder", || {
            deploy_contract(&sha256_static!("pile"), &code)
        });
        let ((), started) = run(&env, "founder", || {
            SandpileClient::new(&pile).initialize(Terms {
                side,
                currency: Address::new(currency),
                price: PRICE,
                share_ppm: PPM / grid::most_of_one_colour(side),
            })
        });
        run(&env, "pourer", || {
            ERC20Client::new(&currency).adjust_allowance(&pile, i128::MAX / 2)
        });
        Self {
            env,
            pile,
            side,
            started,
        }
    }

    fn client(&self) -> SandpileClient {
        SandpileClient::new(&self.pile)
    }

    fn pour(&self, cell: u32, grains: i128) -> Cost {
        run(&self.env, "pourer", || self.client().pour(cell, grains)).1
    }

    fn topple(&self, named: Cells) -> (Toppling, Cost) {
        run(&self.env, "toppler", || self.client().topple(named))
    }

    fn unstable(&self) -> (Cells, Cost) {
        run(&self.env, "viewer", || self.client().unstable())
    }

    // Move on to a block whose cells of `colour` may topple. Reading the colour takes a block.
    fn to_colour(&self, colour: u32) {
        if run(&self.env, "viewer", || self.client().colour()).0 == colour {
            self.env.advance_block();
        }
    }

    // Pour `grains` onto each of `cells`, 32 pours a transaction.
    fn pour_each(&self, cells: &[u32], grains: i128) {
        for chunk in cells.chunks(32) {
            run(&self.env, "pourer", || {
                for &cell in chunk {
                    self.client().pour(cell, grains);
                }
            });
        }
    }

    fn grains(&self) -> Vec<i128> {
        let mut grains = Vec::new();
        for y in 0..self.side {
            let row = run(&self.env, "viewer", || self.client().row(y)).0;
            grains.extend_from_slice(&row[..self.side as usize]);
        }
        grains
    }

    fn of_colour(&self, colour: u32) -> Vec<u32> {
        (0..self.side * self.side)
            .filter(|&cell| grid::colour(self.side, cell) == colour)
            .collect()
    }
}

fn set(list: &[u32]) -> Cells {
    let mut cells = NO_CELLS;
    for &cell in list {
        grid::insert(&mut cells, cell);
    }
    cells
}

// The largest pile: starting it, pouring, and toppling one cell, a row's worth, and every cell of
// a colour in one call, the most a call can topple.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_largest_pile_fits_the_guest_rv32() {
    let f = Fixture::new(grid::MAX_SIDE);
    println!("initialize, 1,024 cells: {:?}", f.started);
    assert!(f.started.stack <= STACK);

    let white = f.of_colour(0);
    f.pour_each(&white, 7);
    let poured = f.pour(white[0], 7);
    println!("pour: {poured:?}");
    assert!(poured.gas <= POUR_GAS);

    let (unstable, scanned) = f.unstable();
    println!("unstable, 1,024 cells: {scanned:?}");
    assert_eq!(unstable, set(&white));

    for (count, label) in [(1, "1 cell"), (16, "16 cells"), (white.len(), "512 cells")] {
        // Top the cells up, so that every one named topples.
        f.pour_each(&white[..count], 7);
        f.to_colour(0);
        let (done, cost) = f.topple(set(&white[..count]));
        println!("topple {label}: {cost:?}");
        assert_eq!(done.cells as usize, count);
        assert!(cost.gas <= topple_gas(count as u32), "{label}: {cost:?}");
        assert!(cost.stack <= STACK);
    }
}

// The guest topples a crowd's pours into the pile the reference makes one cell at a time.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_ends_in_the_reference_pile_rv32() {
    let side = 9;
    let f = Fixture::new(side);
    let centre = side * side / 2;
    let pours = [
        (centre, 300),
        (0, 40),
        (side * side - 1, 41),
        (centre - 2, 13),
    ];
    for (cell, grains) in pours {
        f.pour(cell, grains);
    }
    // Name every cell, in two blocks in a row, so that both colours topple; until none can.
    let every = set(&(0..side * side).collect::<Vec<_>>());
    let mut blocks = 0;
    while f.unstable().0 != NO_CELLS {
        f.topple(every);
        f.topple(every);
        blocks += 2;
        assert!(blocks < 10_000);
    }

    let mut pile = vec![0; (side * side) as usize];
    for (cell, grains) in pours {
        pile[cell as usize] += grains;
    }
    grid::stabilize(side, &mut pile);
    assert_eq!(f.grains(), pile);
    println!("settled in {blocks} toppling blocks");
}
