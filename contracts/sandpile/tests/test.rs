use erc20::{ERC20Client, ERC20MetadataClient};
use sandpile::grid::{self, Cells, NO_CELLS, Work};
use sandpile::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// What a grain costs, in the currency.
const PRICE: i128 = 1_000;

// The currency each person starts with.
const FUNDS: i128 = 1_000_000_000_000_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

// The largest share a pile of `side` allows: every cell toppling in a block takes at
// most the whole pot.
fn most_share(side: u32) -> u32 {
    PPM / (side * side)
}

fn cells(list: &[u32]) -> Cells {
    let mut set = NO_CELLS;
    for &cell in list {
        grid::insert(&mut set, cell);
    }
    set
}

// A small, seeded generator, so that the crowds below are random and the same on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn conflicts(result: TryCommitResult) -> Vec<DbConflictCode> {
    match result {
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticAll {
            conflicts,
        }) => conflicts.iter().map(|c| c.code).collect(),
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticFirst {
            first,
        }) => vec![first.code],
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/////////////////////// The fixture ///////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    pile: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(side: u32, people: &[&str]) -> Self {
        Self::with(Storage::Free, side, most_share(side), people)
    }

    // A pile of `side`, started in the transaction that deploys it. Each of `people` holds the
    // currency, and grants the pile an allowance on it.
    fn with(storage: Storage, side: u32, share_ppm: u32, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        if storage == Storage::Priced {
            // The native token pays for its own balance and allowance rows, like any token.
            for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                env.setup_grant_storage_tokens(who, NATIVE as i64);
            }
        }

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&founder, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&currency).mint(holder, FUNDS);
                }
            }))
        })
        .assert_success();
        env.advance_block();

        let terms = Terms {
            side,
            currency: Address::new(currency),
            price: PRICE,
            share_ppm,
        };
        let needed = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                let prices = env.get_current_cost_model().as_xdr();
                storage_needed(
                    side,
                    prices.base_data_item_cost,
                    prices.bytestring_cost_per_byte,
                )
            }
        };

        // Deploy and start the pile in one transaction, so nobody can start it first.
        let mut pile = founder;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                pile = deploy_contract(&sha256_static!("pile"), code.as_hash());
                if needed > 0 {
                    native.transfer(&pile, needed);
                }
                SandpileClient::new(&pile).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let who = *who;
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&pile, FUNDS);
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            pile,
            currency,
            terms,
        }
    }

    fn side(&self) -> u32 {
        self.terms.side
    }

    // Run `f` against the pile as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(SandpileClient) -> R,
    ) -> TransactResult {
        let pile = self.pile;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(SandpileClient::new(&pile))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(SandpileClient) + 'static,
    ) -> MockTransactionHandler {
        let pile = self.pile;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(SandpileClient::new(&pile))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: SandpileError,
        f: impl FnOnce(SandpileClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<SandpileError>(), Some(error));
        });
    }

    fn next_block(&self) {
        self.env.advance_block();
    }

    fn pour(&self, who: &str, cell: u32, grains: i128) -> i128 {
        self.call(who, move |c| c.pour(cell, grains))
            .assert_return_as::<i128>()
    }

    fn topple(&self, who: &str, named: Cells) -> Toppling {
        self.call(who, move |c| c.topple(named))
            .assert_return_as::<Toppling>()
    }

    // Topple every unstable cell as `who`, block after block, until the pile is stable. Returns
    // how many blocks that took.
    fn settle(&self, who: &str) -> u32 {
        for blocks in 0..100_000 {
            self.next_block();
            let unstable = self.unstable();
            if unstable == NO_CELLS {
                return blocks;
            }
            self.topple(who, unstable);
        }
        panic!("the pile did not settle");
    }

    fn unstable(&self) -> Cells {
        self.call("viewer", |c| c.unstable())
            .assert_return_as::<Cells>()
    }

    fn cell(&self, cell: u32) -> i128 {
        self.call("viewer", move |c| c.cell(cell))
            .assert_return_as::<i128>()
    }

    // Every cell's grains, as of this block's start.
    fn grains(&self) -> Vec<i128> {
        let side = self.side();
        let mut grains = Vec::new();
        for y in 0..side {
            let row = self
                .call("viewer", move |c| c.row(y))
                .assert_return_as::<[i128; grid::MAX_SIDE as usize]>();
            grains.extend_from_slice(&row[..side as usize]);
        }
        grains
    }

    fn pot(&self) -> i128 {
        self.call("viewer", |c| c.pot()).assert_return_as::<i128>()
    }

    fn totals(&self) -> Totals {
        self.call("viewer", |c| c.totals())
            .assert_return_as::<Totals>()
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // The currency `who` holds.
    fn funds(&self, who: &str) -> i128 {
        self.balance(&self.currency, &addr(who))
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }

    // The cell at (`x`, `y`).
    fn at(&self, x: u32, y: u32) -> u32 {
        y * self.side() + x
    }
}

// The pile `pours` make, stabilized one cell at a time, and what that took.
fn reference(side: u32, pours: &[(u32, i128)]) -> (Vec<i128>, Work) {
    let mut pile = vec![0; (side * side) as usize];
    for &(cell, grains) in pours {
        pile[cell as usize] += grains;
    }
    let work = grid::stabilize(side, &mut pile);
    (pile, work)
}

/////////////////////// Starting //////////////////////////////////////////////////////////////////

#[test]
fn a_pile_starts_empty() {
    let f = Fixture::new(8, &[]);
    assert_eq!(f.grains(), vec![0; 64]);
    assert_eq!(f.unstable(), NO_CELLS);
    assert_eq!(f.pot(), 0);
    assert_eq!(f.totals(), Totals::default());
    let terms = f.terms;
    assert_eq!(
        f.call("viewer", |c| c.terms()).assert_return_as::<Terms>(),
        terms
    );
}

#[test]
fn terms_are_checked() {
    let f = Fixture::new(8, &[]);
    f.refused("founder", SandpileError::AlreadyInitialized, |c| {
        c.try_initialize(unchecked_terms(8)).unwrap_err()
    });

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let good = unchecked_terms(8);
    let pile = deploy_for_test(&env, &code);
    let bad = [
        Terms { side: 0, ..good },
        Terms { side: 33, ..good },
        Terms {
            currency: Address::new(ContractAddress::default()),
            ..good
        },
        Terms {
            currency: Address::new(ADDRESS_NATIVE_TOKEN),
            ..good
        },
        Terms {
            currency: Address::new(pile),
            ..good
        },
        Terms { price: 0, ..good },
        Terms { price: -1, ..good },
        Terms {
            price: i128::MAX / MAX_POUR + 1,
            ..good
        },
        Terms {
            share_ppm: most_share(8) + 1,
            ..good
        },
        Terms {
            side: 7,
            share_ppm: PPM / 48,
            ..good
        },
    ];
    for terms in bad {
        env.transact(|tx| {
            tx.call(&addr("founder")).run(move || {
                let error = SandpileClient::new(&pile)
                    .try_initialize(terms)
                    .unwrap_err();
                assert_eq!(
                    error.try_as::<SandpileError>(),
                    Some(SandpileError::InvalidTerms),
                    "{terms:?}: {error:?}"
                );
            })
        })
        .assert_success();
    }
    // The largest pile, at the largest share, and a pile of one cell.
    for terms in [
        Terms {
            side: 32,
            share_ppm: most_share(32),
            ..good
        },
        Terms {
            side: 1,
            share_ppm: PPM,
            ..good
        },
        Terms {
            side: 7,
            share_ppm: PPM / 49,
            ..good
        },
    ] {
        let pile = deploy_for_test(&env, &code);
        env.transact(|tx| {
            tx.call(&addr("founder"))
                .run(move || SandpileClient::new(&pile).initialize(terms))
        })
        .assert_success();
    }
}

// Terms whose currency is an address that holds no token: `initialize` does not look.
fn unchecked_terms(side: u32) -> Terms {
    Terms {
        side,
        currency: Address::new(addr("some-token")),
        price: PRICE,
        share_ppm: most_share(side),
    }
}

fn deploy_for_test(env: &TestEnvironmentHandle, code: &MockContract) -> ContractAddress {
    let mut pile = ContractAddress::default();
    env.transact(|tx| {
        tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
            pile = deploy_contract(&crypto::sha256(pile_salt().as_bytes()), code.as_hash());
        }))
    })
    .assert_success();
    env.advance_block();
    pile
}

fn pile_salt() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("pile-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/////////////////////// Pouring ///////////////////////////////////////////////////////////////////

#[test]
fn a_pour_adds_grains_and_pays_the_pot() {
    let f = Fixture::new(8, &["alice"]);
    let centre = f.at(4, 4);
    assert_eq!(f.pour("alice", centre, 3), 3 * PRICE);
    f.next_block();
    assert_eq!(f.cell(centre), 3);
    assert_eq!(f.pot(), 3 * PRICE);
    assert_eq!(f.funds("alice"), FUNDS - 3 * PRICE);
    assert_eq!(f.balance(&f.currency, &f.pile), 3 * PRICE);
    assert_eq!(
        f.totals(),
        Totals {
            poured: 3,
            ..Totals::default()
        }
    );
    // Three grains are stable.
    assert_eq!(f.unstable(), NO_CELLS);
}

#[test]
fn a_pour_is_onto_the_pile_and_of_some_grains() {
    let f = Fixture::new(8, &["alice"]);
    f.refused("alice", SandpileError::NoSuchCell, |c| {
        c.try_pour(64, 1).unwrap_err()
    });
    for grains in [0, -1, MAX_POUR + 1] {
        f.refused("alice", SandpileError::InvalidGrains, |c| {
            c.try_pour(0, grains).unwrap_err()
        });
    }
    assert_eq!(f.pour("alice", 63, MAX_POUR), MAX_POUR * PRICE);
}

// Thirty pourers pour onto one cell in one block. Each pour adds, and additions merge: all
// thirty land.
#[test]
fn a_crowd_pours_onto_one_cell_in_one_block() {
    let crowd = names("pourer", 30);
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(8, &people);
    let centre = f.at(4, 4);

    let mut txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(n, pourer)| f.pending(pourer, move |c| assert!(c.pour(centre, n as i128 + 1) > 0)))
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.next_block();

    let total = (1..=30).sum::<i128>();
    assert_eq!(f.cell(centre), total);
    assert_eq!(f.pot(), total * PRICE);
    assert_eq!(f.totals().poured, total);
}

/////////////////////// Toppling //////////////////////////////////////////////////////////////////

// Poured grains rest for the rest of their block, and topple from the next. Each toppling gives a
// grain to each neighbour, and a cell on the edge loses the grains it gives past it.
#[test]
fn poured_grains_rest_a_block_before_they_topple() {
    let f = Fixture::new(8, &["alice", "tom"]);
    let (centre, corner) = (f.at(4, 4), f.at(0, 0));
    let both = cells(&[corner, centre]);
    // One transaction pours, then tries to topple what it poured.
    f.call("alice", move |c| {
        c.pour(centre, 4);
        c.pour(corner, 4);
        assert_eq!(c.topple(both), Toppling::default());
    });

    f.next_block();
    assert_eq!(f.unstable(), both);
    let done = f.topple("tom", both);
    assert_eq!(done.cells, 2);
    assert_eq!(done.topplings, 2);
    assert_eq!(done.fallen, 2);
    f.next_block();

    let mut expected = vec![0; 64];
    for cell in [
        f.at(3, 4),
        f.at(5, 4),
        f.at(4, 3),
        f.at(4, 5),
        f.at(1, 0),
        f.at(0, 1),
    ] {
        expected[cell as usize] = 1;
    }
    assert_eq!(f.grains(), expected);
    assert_eq!(
        f.totals(),
        Totals {
            poured: 8,
            topplings: 2,
            fallen: 2,
        }
    );
}

// A cell with `4k` grains or more topples `k` times at once, in one write.
#[test]
fn a_cell_topples_as_many_times_as_its_grains_allow() {
    let f = Fixture::new(8, &["alice", "tom"]);
    let edge = f.at(0, 4);
    f.pour("alice", edge, 4 * 1_000 + 3);
    f.next_block();
    let done = f.topple("tom", cells(&[edge]));
    assert_eq!(done.topplings, 1_000);
    assert_eq!(done.fallen, 1_000);
    f.next_block();
    assert_eq!(f.cell(edge), 3);
    for neighbour in [f.at(1, 4), f.at(0, 3), f.at(0, 5)] {
        assert_eq!(f.cell(neighbour), 1_000);
    }
}

// One transaction topples a cell, pours four grains back onto it, and topples it again, twice.
// The poured grains rest, so only the first toppling happens, and it is paid for once.
#[test]
fn a_transaction_cannot_topple_its_own_pours() {
    let f = Fixture::new(8, &["alice", "mallory"]);
    let cell = f.at(3, 3);
    f.pour("alice", cell, 4);
    f.pour("alice", f.at(6, 6), 996);
    f.next_block();
    let pot = f.pot();
    assert_eq!(pot, 1_000 * PRICE);

    let one = cells(&[cell]);
    let done = f
        .call("mallory", move |c| {
            let first = c.topple(one);
            assert_eq!(first.cells, 1);
            for _ in 0..2 {
                c.pour(cell, 4);
                assert_eq!(c.topple(one), Toppling::default());
            }
            first
        })
        .assert_return_as::<Toppling>();
    let share = pot * i128::from(f.terms.share_ppm) / i128::from(PPM);
    assert_eq!(done.paid, share);
    f.next_block();
    assert_eq!(f.funds("mallory"), FUNDS + share - 8 * PRICE);
    assert_eq!(f.cell(cell), 8);
    assert_eq!(f.totals().topplings, 1);
}

// One transaction topples a cell, then its four neighbours, each of which gives it a grain, then
// the cell again. The grains its neighbours gave it rest, so it topples once, and is paid for once.
#[test]
fn a_cell_topples_once_a_block_however_a_transaction_feeds_it() {
    let f = Fixture::new(8, &["alice", "mallory"]);
    let centre = f.at(4, 4);
    let around = [f.at(3, 4), f.at(5, 4), f.at(4, 3), f.at(4, 5)];
    for cell in [centre].iter().chain(&around) {
        f.pour("alice", *cell, 4);
    }
    f.next_block();

    let (one, four) = (cells(&[centre]), cells(&around));
    let done = f
        .call("mallory", move |c| {
            let mut done = c.topple(one);
            done.cells += c.topple(four).cells;
            done.cells += c.topple(one).cells;
            done
        })
        .assert_return_as::<Toppling>();
    assert_eq!(done.cells, 5);
    f.next_block();
    assert_eq!(f.cell(centre), 4);
    assert_eq!(f.totals().topplings, 5);
}

// A cell whose grains are split between its slots, fewer than four in each, gathers them when it
// is named, and topples in the next block. Stable cells, and cells with nothing rested, are
// skipped.
#[test]
fn a_named_cell_gathers_its_grains_and_topples_next() {
    let f = Fixture::new(8, &["alice", "tom"]);
    let (split, stable) = (f.at(2, 2), f.at(6, 6));
    f.pour("alice", split, 2);
    f.pour("alice", stable, 3);
    f.next_block();
    f.pour("alice", split, 3);
    f.next_block();
    assert_eq!(f.cell(split), 5);
    assert_eq!(f.unstable(), cells(&[split]));

    let named = cells(&[split, stable]);
    assert_eq!(f.topple("tom", named).cells, 0);
    f.next_block();
    assert_eq!(f.cell(split), 5);
    assert_eq!(f.topple("tom", named).cells, 1);
    f.next_block();
    assert_eq!(f.cell(split), 1);
    assert_eq!(f.cell(stable), 3);
    assert_eq!(f.unstable(), NO_CELLS);
}

#[test]
fn cells_past_the_pile_are_refused() {
    let f = Fixture::new(5, &["tom"]);
    f.refused("tom", SandpileError::NoSuchCell, |c| {
        c.try_topple(cells(&[25])).unwrap_err()
    });
    f.refused("tom", SandpileError::NoSuchCell, |c| {
        c.try_topple(cells(&[0, grid::MAX_CELLS - 1])).unwrap_err()
    });
    f.refused("viewer", SandpileError::NoSuchCell, |c| {
        c.try_cell(25).unwrap_err()
    });
    f.refused("viewer", SandpileError::NoSuchCell, |c| {
        c.try_row(5).unwrap_err()
    });
}

/////////////////////// One block /////////////////////////////////////////////////////////////////

// Two topplers topple one cell in one block. Each takes all its grains, so between them they
// would take more than it held when the block began. The runtime admits the first, and leaves the
// second out of the block, paid nothing.
#[test]
fn two_topplings_of_one_cell_in_one_block_conflict() {
    let f = Fixture::new(8, &["alice", "tom", "tess"]);
    let cell = f.at(3, 3);
    f.pour("alice", cell, 7);
    f.next_block();
    let pot = f.pot();

    let mut tom = f.pending("tom", move |c| {
        assert_eq!(c.topple(cells(&[cell])).cells, 1)
    });
    let mut tess = f.pending("tess", move |c| {
        assert_eq!(c.topple(cells(&[cell])).cells, 1)
    });
    assert_eq!(tom.try_commit_transaction(), TryCommitResult::Ok);
    let refused = conflicts(tess.try_commit_transaction());
    assert!(!refused.is_empty());
    drop((tom, tess));
    f.next_block();

    assert_eq!(f.cell(cell), 3);
    assert_eq!(f.totals().topplings, 1);
    let paid = pot * i128::from(f.terms.share_ppm) / i128::from(PPM);
    assert_eq!(f.funds("tom"), FUNDS + paid);
    assert_eq!(f.funds("tess"), FUNDS);
}

// Topplings of different cells in one block all land, though they add to the same neighbours.
#[test]
fn topplings_of_different_cells_land_together() {
    let f = Fixture::new(8, &["alice", "tom", "tess"]);
    // Both are neighbours of (2, 1).
    let (left, right) = (f.at(1, 1), f.at(3, 1));
    f.pour("alice", left, 4);
    f.pour("alice", right, 4);
    f.next_block();

    let mut tom = f.pending("tom", move |c| {
        assert_eq!(c.topple(cells(&[left])).cells, 1)
    });
    let mut tess = f.pending("tess", move |c| {
        assert_eq!(c.topple(cells(&[right])).cells, 1)
    });
    assert_eq!(tess.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(tom.try_commit_transaction(), TryCommitResult::Ok);
    drop((tom, tess));
    f.next_block();

    assert_eq!(f.cell(f.at(2, 1)), 2);
    assert_eq!(f.cell(left), 0);
    assert_eq!(f.cell(right), 0);
    assert!(f.funds("tom") > FUNDS);
    assert!(f.funds("tess") > FUNDS);
}

// A pour onto a cell and a toppling of it share a block. The toppling takes what the cell began the
// block with; the poured grains count from the next block.
#[test]
fn a_pour_and_a_toppling_of_one_cell_share_a_block() {
    let f = Fixture::new(8, &["alice", "bob", "tom"]);
    let cell = f.at(2, 2);
    f.pour("alice", cell, 5);
    f.next_block();

    let mut bob = f.pending("bob", move |c| assert!(c.pour(cell, 8) > 0));
    let mut tom = f.pending("tom", move |c| {
        assert_eq!(c.topple(cells(&[cell])).topplings, 1)
    });
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(tom.try_commit_transaction(), TryCommitResult::Ok);
    drop((bob, tom));
    f.next_block();
    assert_eq!(f.cell(cell), 5 - 4 + 8);
}

// Grains poured in a block count from the next. A cell holds four grains, Bob pours four more,
// and two topplers each topple the cell once, in one block. Between them they take eight, which
// is what the cell will hold, but more than it began the block with: the runtime admits one.
#[test]
fn a_pour_makes_no_room_for_another_toppling_in_its_block() {
    let f = Fixture::new(8, &["alice", "bob", "tom", "tess"]);
    let cell = f.at(2, 2);
    f.pour("alice", cell, 4);
    f.next_block();

    let mut bob = f.pending("bob", move |c| assert!(c.pour(cell, 4) > 0));
    let mut tom = f.pending("tom", move |c| {
        assert_eq!(c.topple(cells(&[cell])).topplings, 1)
    });
    let mut tess = f.pending("tess", move |c| {
        assert_eq!(c.topple(cells(&[cell])).topplings, 1)
    });
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(tom.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(tess.try_commit_transaction()).is_empty());
    drop((bob, tom, tess));
    f.next_block();
    assert_eq!(f.cell(cell), 4);
}

// Two neighbours hold six grains each. Toppled one at a time, the first gives the second a grain,
// the second topples, and gives one back: three grains each, and neither can topple again.
//
// Suppose a toppling could spend grains given in its own block. Each of two transactions topples
// both cells once, taking four grains from each and giving one back: three from each cell, six
// between them. Each cell began the block with six, so the runtime would admit both transactions,
// and leave both cells empty, which no order of topplings does.
//
// Here the grains each cell is given rest in its fresh slot, and each transaction takes all six
// of each cell's rested grains: the runtime admits one of them.
#[test]
fn neighbours_cannot_topple_on_each_others_grains() {
    let f = Fixture::new(4, &["alice", "tom", "tess"]);
    let (left, right) = (f.at(1, 1), f.at(2, 1));
    f.pour("alice", left, 6);
    f.pour("alice", right, 6);
    f.next_block();

    let both = cells(&[left, right]);
    let mut tom = f.pending("tom", move |c| {
        c.topple(both);
    });
    let mut tess = f.pending("tess", move |c| {
        c.topple(both);
    });
    assert_eq!(tom.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(tess.try_commit_transaction()).is_empty());
    drop((tom, tess));

    f.settle("tom");
    let (expected, work) = reference(4, &[(left, 6), (right, 6)]);
    assert_eq!(f.grains(), expected);
    assert_eq!(f.cell(left), 3);
    assert_eq!(f.cell(right), 3);
    assert_eq!(f.totals().topplings, work.topplings);
}

/////////////////////// The abelian property //////////////////////////////////////////////////////

// A crowd pours and topples a pile at random for a while: each block, pourers pour onto random
// cells, and topplers each name a random half of the unstable cells, so that they often name the
// same ones. The block's transactions commit in a random order, and those that would topple a cell
// another has toppled are left out. Then a keeper topples until the pile is stable.
//
// It ends in the pile the pours make, stabilized one cell at a time, after the same number of
// topplings, and the same grains off the edge.
fn crowd(side: u32, seed: u64, blocks: u32) {
    let pourers = names("pourer", 6);
    let topplers = names("toppler", 6);
    let people: Vec<&str> = pourers
        .iter()
        .chain(&topplers)
        .map(String::as_str)
        .chain(["keeper"])
        .collect();
    let f = Fixture::new(side, &people);
    let mut rng = Rng(seed);
    let mut pours = Vec::new();
    let mut left_out = 0;

    for _ in 0..blocks {
        let unstable: Vec<u32> = grid::members(&f.unstable()).collect();
        let mut txs = Vec::new();
        for pourer in &pourers {
            if rng.below(2) == 0 {
                let cell = rng.below(u64::from(side * side)) as u32;
                let grains = 1 + rng.below(12) as i128;
                pours.push((cell, grains));
                txs.push(f.pending(pourer, move |c| assert!(c.pour(cell, grains) > 0)));
            }
        }
        for toppler in &topplers {
            let named: Vec<u32> = unstable
                .iter()
                .copied()
                .filter(|_| rng.below(2) == 0)
                .collect();
            txs.push(f.pending(toppler, move |c| {
                c.topple(cells(&named));
            }));
        }
        while !txs.is_empty() {
            let mut tx = txs.swap_remove(rng.below(txs.len() as u64) as usize);
            if tx.try_commit_transaction() != TryCommitResult::Ok {
                left_out += 1;
            }
        }
        f.next_block();
    }
    assert!(left_out > 0, "the topplers never got in each other's way");
    f.settle("keeper");

    let (expected, work) = reference(side, &pours);
    assert_eq!(f.grains(), expected);
    let poured: i128 = pours.iter().map(|(_, grains)| grains).sum();
    assert_eq!(
        f.totals(),
        Totals {
            poured,
            topplings: work.topplings,
            fallen: work.fallen,
        }
    );
    assert_eq!(expected.iter().sum::<i128>(), poured - work.fallen);
}

#[test]
fn a_crowd_ends_in_the_same_pile_whatever_the_order() {
    crowd(6, 0x5eed, 30);
}

#[test]
fn a_crowd_on_a_wider_pile_ends_in_the_same_pile_too() {
    crowd(11, 0xfeed, 30);
    crowd(11, 0xbead, 30);
}

/////////////////////// The pot ///////////////////////////////////////////////////////////////////

// Pours pay the pot, and each cell toppled pays its toppler the share of the pot.
#[test]
fn topplers_are_paid_a_share_of_the_pot_for_each_cell() {
    let f = Fixture::new(8, &["alice", "tom"]);
    let named = [f.at(1, 1), f.at(3, 1), f.at(5, 1)];
    for &cell in &named {
        f.pour("alice", cell, 5);
    }
    f.next_block();
    let pot = 15 * PRICE;
    assert_eq!(f.pot(), pot);

    let done = f.topple("tom", cells(&named));
    let share = i128::from(f.terms.share_ppm);
    assert_eq!(done.paid, pot * share * 3 / i128::from(PPM));
    f.next_block();
    assert_eq!(f.funds("tom"), FUNDS + done.paid);
    assert_eq!(f.pot(), pot - done.paid);
    assert_eq!(f.balance(&f.currency, &f.pile), pot - done.paid);
}

// Every cell of the pile topples in one block, at the largest share, split among four topplers.
// Between them they are paid what the pot held, less rounding, and no more.
#[test]
fn a_block_pays_out_no_more_than_the_pot() {
    let topplers = names("toppler", 4);
    let people: Vec<&str> = topplers
        .iter()
        .map(String::as_str)
        .chain(["alice"])
        .collect();
    let f = Fixture::new(8, &people);
    let every: Vec<u32> = (0..64).collect();
    for &cell in &every {
        f.pour("alice", cell, 4);
    }
    f.next_block();
    let pot = f.pot();
    assert_eq!(pot, 4 * 64 * PRICE);

    let mut txs: Vec<_> = topplers
        .iter()
        .zip(every.chunks(16))
        .map(|(toppler, slice)| {
            let slice = slice.to_vec();
            f.pending(toppler, move |c| {
                assert_eq!(c.topple(cells(&slice)).cells, 16)
            })
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.next_block();

    let paid: i128 = topplers.iter().map(|t| f.funds(t) - FUNDS).sum();
    assert!(paid <= pot);
    assert!(paid > pot - 4);
    assert_eq!(f.pot(), pot - paid);
    assert_eq!(f.balance(&f.currency, &f.pile), pot - paid);
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

// With storage priced, starting the pile pays for every item it will ever store. Pouring and
// toppling only rewrite them: a crowd that pours and topples leaves the pile's native balance where
// it was.
#[test]
fn pours_and_topplings_store_nothing() {
    let crowd = names("pourer", 10);
    let people: Vec<&str> = crowd
        .iter()
        .map(String::as_str)
        .chain(["tom", "tess"])
        .collect();
    let f = Fixture::with(Storage::Priced, 8, most_share(8), &people);
    let started = f.native(&f.pile);
    assert!(started >= 0);

    let centre = f.at(4, 4);
    let mut txs: Vec<_> = crowd
        .iter()
        .map(|pourer| f.pending(pourer, move |c| assert!(c.pour(centre, 40) > 0)))
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.settle("tom");
    assert_eq!(f.native(&f.pile), started);
    assert!(f.totals().topplings > 100);
}

// What `storage_needed` asks the founder for covers what starting the pile costs.
#[test]
fn the_founder_pays_for_the_pile_at_its_start() {
    for side in [1, 8, 32] {
        let f = Fixture::with(Storage::Priced, side, most_share(side), &[]);
        let prices = f.env.get_current_cost_model().as_xdr();
        let needed = storage_needed(
            side,
            prices.base_data_item_cost,
            prices.bytestring_cost_per_byte,
        );
        let spent = needed - f.native(&f.pile);
        assert!(
            spent > 0 && spent <= needed,
            "side {side}: {spent} of {needed}"
        );
    }
}

#[test]
fn the_largest_item_fits_its_size() {
    let terms = Terms {
        side: grid::MAX_SIDE,
        currency: Address::new(addr("currency")),
        price: i128::MAX,
        share_ppm: u32::MAX,
    };
    assert!(encode_xdr(&terms).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// 1,200 grains poured onto the middle of a 31 × 31 pile, and toppled by four topplers who split
// the rows between them, make the picture in the README: what the reference makes, after 26,743
// topplings, none of which reaches the edge.
#[test]
fn the_middle_of_the_pile_makes_the_picture() {
    let topplers = names("toppler", 4);
    let people: Vec<&str> = topplers
        .iter()
        .map(String::as_str)
        .chain(["alice"])
        .collect();
    let side = 31;
    let f = Fixture::new(side, &people);
    let middle = f.at(15, 15);
    f.pour("alice", middle, 1_200);

    // Each toppler names every cell of its rows, every block, and every ten blocks they look to
    // see whether the pile has settled.
    let rows: Vec<Cells> = (0..topplers.len())
        .map(|n| {
            let mine: Vec<u32> = (0..side * side)
                .filter(|cell| (cell / side) as usize % topplers.len() == n)
                .collect();
            cells(&mine)
        })
        .collect();
    let mut blocks = 0;
    loop {
        f.next_block();
        if blocks % 10 == 0 && f.unstable() == NO_CELLS {
            break;
        }
        let mut txs: Vec<_> = topplers
            .iter()
            .zip(&rows)
            .map(|(toppler, mine)| {
                let mine = *mine;
                f.pending(toppler, move |c| {
                    c.topple(mine);
                })
            })
            .collect();
        for tx in &mut txs {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        blocks += 1;
        assert!(blocks < 10_000, "the pile did not settle");
    }

    let (expected, work) = reference(side, &[(middle, 1_200)]);
    assert_eq!(f.grains(), expected);
    assert_eq!(
        f.totals(),
        Totals {
            poured: 1_200,
            topplings: 26_743,
            fallen: 0,
        }
    );
    assert_eq!(work.topplings, 26_743);
    println!("settled in {blocks} blocks");
    for y in 0..side {
        let row: String = (0..side)
            .map(|x| [" ", "░", "▒", "▓"][expected[(y * side + x) as usize] as usize].repeat(2))
            .collect();
        println!("{}", row.trim_end());
    }
}
