use barter::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// What each trader holds of every good: plenty for any lot these tests list.
const HOLDING: i128 = 1_000;

// When storage is priced: the native tokens each party starts with, and the listing fee.
const NATIVE: i128 = 100_000_000;
const FEE: i128 = 5_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// Blocks are a second apart from the start. Listing runs for a minute, ranking for another, and
// a trade must happen within the hour.
fn listing_end() -> TimePoint {
    start() + TimeSpan::from_secs(60)
}
fn ranking_end() -> TimePoint {
    start() + TimeSpan::from_secs(120)
}
fn trade_by() -> TimePoint {
    start() + TimeSpan::from_secs(3_600)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every trader bonded for their entries and paying a listing fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageCost {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    barter: ContractAddress,
    // One token for each good, which every trader holds `HOLDING` of.
    goods: Vec<Address<ERC20Client>>,
    terms: Terms,
}

impl Fixture {
    fn new(traders: &[String], goods: usize, max_traders: u32) -> Self {
        Self::with_storage_cost(traders, goods, max_traders, StorageCost::Free)
    }

    // A round for `traders`, each holding every one of `goods` tokens, with their allowances
    // granted. Returns in a block before listing closes.
    fn with_storage_cost(
        traders: &[String],
        goods: usize,
        max_traders: u32,
        storage: StorageCost,
    ) -> Self {
        let env = match storage {
            StorageCost::Free => TestEnvironment::no_cost(),
            StorageCost::Priced => TestEnvironment::default(),
        };
        let organizer = addr("organizer");
        let traders: Vec<_> = traders.iter().map(|t| addr(t)).collect();
        let (listing_fee, bond, token_reserve) = match storage {
            StorageCost::Free => (0, 0, 0),
            StorageCost::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in traders.iter().chain([&organizer, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                (FEE, bond_needed(full_ranking_cost(&env)), NATIVE / 10)
            }
        };
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let terms = Terms {
            listing_end: listing_end(),
            ranking_end: ranking_end(),
            trade_by: trade_by(),
            max_traders,
            listing_fee,
            bond,
        };

        let mut barter = ContractAddress::default();
        let mut tokens: Vec<Address<ERC20Client>> = Vec::new();
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                for good in 0..goods {
                    let nonce = Hash::hash(&("good", good as u32));
                    let token = deploy_contract(&nonce, token_code.as_hash());
                    if token_reserve > 0 {
                        native.transfer(&token, token_reserve);
                    }
                    ERC20MetadataClient::new(&token).initialize(&organizer, None, None, Some(0));
                    for trader in &traders {
                        ERC20Client::new(&token).mint(trader, HOLDING);
                    }
                    tokens.push(Address::new(token));
                }

                // Deploy and start the round in one transaction, so nobody can start it first.
                barter = deploy_contract(&sha256_static!("barter"), code.as_hash());
                if bond > 0 {
                    native.transfer(&barter, reserve_needed(bond));
                }
                BarterClient::new(&barter).initialize(terms);
            }))
        })
        .assert_success();
        // The tokens are visible to other transactions from the next block.
        env.advance_block();

        for trader in &traders {
            let tokens = tokens.clone();
            env.transact(|tx| {
                tx.call(trader).run(move || {
                    for token in &tokens {
                        token.client().adjust_allowance(&barter, HOLDING);
                    }
                    if bond > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&barter, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            barter,
            goods: tokens,
            terms,
        }
    }

    // Run `f` against the round as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(BarterClient) -> R) -> TransactResult {
        let barter = self.barter;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(BarterClient::new(&barter))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(BarterClient) + 'static,
    ) -> MockTransactionHandler {
        let barter = self.barter;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(BarterClient::new(&barter))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: BarterError, f: impl FnOnce(BarterClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<BarterError>(), Some(error));
        });
    }

    fn list(&self, trader: &str, good: usize, amount: i128) {
        let lot = Lot {
            token: self.goods[good],
            amount,
        };
        self.call(trader, |c| c.list(lot));
    }

    fn rank(&self, trader: &str, wants: &[&str]) {
        let wants: Wants = wants.iter().map(|w| addr(w)).collect();
        self.call(trader, |c| c.rank(wants));
    }

    fn trade(&self) -> Outcome {
        self.env.advance_block_at(ranking_end());
        let outcome = self
            .call("anyone", |c| c.trade())
            .assert_return_as::<Outcome>();
        self.env.advance_block();
        outcome
    }

    fn claim(&self, trader: &str) -> Lot {
        let trader = addr(trader);
        self.call("anyone", |c| c.claim(&trader))
            .assert_return_as::<Lot>()
    }

    fn balance(&self, token: &ContractAddress, holder: &str) -> i128 {
        let (token, holder) = (*token, addr(holder));
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        self.call("viewer", move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // What `holder` holds of each good.
    fn holds(&self, holder: &str) -> Vec<i128> {
        self.goods
            .iter()
            .map(|good| self.balance(good.address(), holder))
            .collect()
    }

    // What the round's contract holds of each good.
    fn round_holds(&self) -> Vec<i128> {
        let barter = self.barter;
        self.goods
            .iter()
            .map(|good| {
                let good = *good;
                self.call("viewer", move |_| good.client().get_balance_of(&barter))
                    .assert_return_as::<i128>()
            })
            .collect()
    }
}

// The network's price of the largest entry a trader stores, a full ranking: a length and
// `MAX_WANTS` addresses.
fn full_ranking_cost(env: &TestEnvironmentHandle) -> i128 {
    env.get_current_cost_model()
        .bytestring_cost(4 + 32 * cycles::MAX_WANTS)
}

// The codes of the conflicts that kept a transaction out of its block.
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

const APPLES: usize = 0;
const BREAD: usize = 1;
const CHEESE: usize = 2;

// Alice brings apples and wants bread. Bob brings bread and wants cheese. Carol brings cheese and
// wants apples. No two of them would swap with each other, so a market of pairwise trades leaves
// all three where they started. The round finds the cycle, and each gets what they wanted.
#[test]
fn three_traders_swap_round_a_cycle() {
    let traders = ["alice", "bob", "carol"].map(String::from);
    let f = Fixture::new(&traders, 3, 10);
    f.list("alice", APPLES, 10);
    f.list("bob", BREAD, 20);
    f.list("carol", CHEESE, 30);
    f.env.advance_block();
    f.rank("alice", &["bob"]);
    f.rank("bob", &["carol"]);
    f.rank("carol", &["alice"]);

    assert_eq!(
        f.trade(),
        Outcome {
            traders: 3,
            moved: 3
        }
    );
    let bob = addr("bob");
    let receives = f.call("viewer", |c| c.receives(&addr("alice")));
    assert_eq!(
        receives.assert_return_as::<Option<ContractAddress>>(),
        Some(bob)
    );

    // Claims for different traders do not conflict: all three land in one block.
    let alice_gets = f.claim("alice");
    assert_eq!(alice_gets.token, f.goods[BREAD]);
    assert_eq!(alice_gets.amount, 20);
    f.claim("bob");
    f.claim("carol");
    f.env.advance_block();

    assert_eq!(f.holds("alice"), [HOLDING - 10, HOLDING + 20, HOLDING]);
    assert_eq!(f.holds("bob"), [HOLDING, HOLDING - 20, HOLDING + 30]);
    assert_eq!(f.holds("carol"), [HOLDING + 10, HOLDING, HOLDING - 30]);
    assert_eq!(f.round_holds(), [0, 0, 0]);
}

// Nobody leaves with less than they brought. Alice and Bob each want the other's lot most, and
// swap. Carol wanted Alice's lot, which is gone, and ranked nothing else she would take: she keeps
// her own. Dan never ranks, and keeps his. Erin ranks someone who never listed, which is passed
// over.
#[test]
fn a_trader_whose_wants_are_gone_keeps_their_lot() {
    let traders = ["alice", "bob", "carol", "dan", "erin"].map(String::from);
    let f = Fixture::new(&traders, 3, 10);
    f.list("alice", APPLES, 1);
    f.list("bob", BREAD, 2);
    f.list("carol", CHEESE, 3);
    f.list("dan", APPLES, 4);
    f.list("erin", BREAD, 5);
    f.env.advance_block();
    f.rank("alice", &["bob", "carol"]);
    f.rank("bob", &["alice"]);
    f.rank("carol", &["alice"]);
    f.rank("erin", &["frank"]);

    assert_eq!(
        f.trade(),
        Outcome {
            traders: 5,
            moved: 2
        }
    );
    for (trader, good, amount) in [
        ("alice", BREAD, 2),
        ("bob", APPLES, 1),
        ("carol", CHEESE, 3),
        ("dan", APPLES, 4),
        ("erin", BREAD, 5),
    ] {
        let lot = f.claim(trader);
        assert_eq!((lot.token, lot.amount), (f.goods[good], amount), "{trader}");
    }
}

// The crowd for the one-block tests: a ring in which each trader wants the next one's lot most,
// and the one after that second.
const CROWD: usize = 120;

fn crowd_wants(i: usize) -> Wants {
    [1, 2]
        .iter()
        .map(|step| addr(&format!("trader-{}", (i + step) % CROWD)))
        .collect()
}

// Run one transaction for each trader in the crowd in a single block, each executed before any
// commits, and commit them in the order `order` gives. Each must commit.
fn crowd_in_one_block(
    f: &Fixture,
    order: impl Iterator<Item = usize>,
    step: impl Fn(usize, BarterClient) + Clone + 'static,
) {
    let mut pending: Vec<_> = (0..CROWD)
        .map(|i| {
            let step = step.clone();
            Some(f.pending(&format!("trader-{i}"), move |c| step(i, c)))
        })
        .collect();
    for i in order {
        let mut tx = pending[i].take().unwrap();
        assert_eq!(
            tx.try_commit_transaction(),
            TryCommitResult::Ok,
            "trader {i} conflicted"
        );
    }
    drop(pending);
    f.env.advance_block();
}

// A crowd lists in one block, ranks in one block, and claims in one block. Nobody's transaction
// conflicts with anybody's, and the order of a block makes no difference: two rounds that commit
// the same listings and rankings in opposite orders trade identically.
#[test]
fn a_crowd_lists_ranks_and_claims_without_conflict_in_any_order() {
    let round = |forward: bool| {
        let f = Fixture::new(&names("trader", CROWD), 1, CROWD as u32);
        let order = |n: usize| -> Box<dyn Iterator<Item = usize>> {
            if forward {
                Box::new(0..n)
            } else {
                Box::new((0..n).rev())
            }
        };
        let good = f.goods[0];
        crowd_in_one_block(&f, order(CROWD), move |i, c| {
            c.list(Lot {
                token: good,
                amount: 1 + i as i128,
            })
        });
        crowd_in_one_block(&f, order(CROWD), |i, c| c.rank(crowd_wants(i)));
        let outcome = f.trade();
        crowd_in_one_block(&f, order(CROWD), move |i, c| {
            // Everyone gets the next trader's lot, round the ring.
            let next = Lot {
                token: good,
                amount: 1 + ((i + 1) % CROWD) as i128,
            };
            assert_eq!(c.claim(&addr(&format!("trader-{i}"))), next);
        });
        (f, outcome)
    };

    let (forward, outcome) = round(true);
    let (_, backward) = round(false);
    assert_eq!(outcome, backward);
    // One cycle round the whole ring: everyone gets the next trader's lot.
    assert_eq!(
        outcome,
        Outcome {
            traders: CROWD as u32,
            moved: CROWD as u32
        }
    );
    // Everyone gave a lot of `1 + i` and got one of `2 + i` (the last got the first's, of 1).
    assert_eq!(
        forward.balance(forward.goods[0].address(), "trader-0"),
        HOLDING + 1
    );
    let last = format!("trader-{}", CROWD - 1);
    assert_eq!(
        forward.balance(forward.goods[0].address(), &last),
        HOLDING - CROWD as i128 + 1
    );
}

// Seats are a merged decrease: more listings in one block than seats left, and the round takes as
// many as it has seats for. The rest cannot commit, and a later listing is refused.
#[test]
fn listings_past_the_last_seat_cannot_commit() {
    let seats = 5;
    let attempts = 7;
    let traders = names("trader", attempts + 1);
    let f = Fixture::new(&traders, 1, seats as u32);
    let good = f.goods[0];
    let mut pending: Vec<_> = traders
        .iter()
        .take(attempts)
        .map(|t| {
            f.pending(t, move |c| {
                c.list(Lot {
                    token: good,
                    amount: 1,
                })
            })
        })
        .collect();
    let results: Vec<_> = pending
        .iter_mut()
        .map(|tx| tx.try_commit_transaction())
        .collect();
    drop(pending);
    let landed = results
        .iter()
        .filter(|r| **r == TryCommitResult::Ok)
        .count();
    assert_eq!(landed, seats);
    for result in results.into_iter().filter(|r| *r != TryCommitResult::Ok) {
        assert_eq!(conflicts(result), vec![DbConflictCode::BoundsExceeded]);
    }
    f.env.advance_block();

    assert_eq!(
        f.call("viewer", |c| c.seats_left())
            .assert_return_as::<u32>(),
        0
    );
    f.refused(&traders[attempts], BarterError::RoundFull, |c| {
        c.try_list(Lot {
            token: good,
            amount: 1,
        })
        .unwrap_err()
    });
}

// A trader's lot is set exclusively, so two listings from one trader in one block cannot both
// commit: the trader escrows one lot, not two under one key. After that, a listing is refused.
#[test]
fn a_trader_lists_once() {
    let f = Fixture::new(&names("trader", 1), 1, 5);
    let good = f.goods[0];
    let list = move |c: BarterClient| {
        c.list(Lot {
            token: good,
            amount: 7,
        })
    };
    let mut a = f.pending("trader-0", list);
    let mut b = f.pending("trader-0", list);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(
        conflicts(b.try_commit_transaction()),
        vec![DbConflictCode::ExclusiveLockDenied]
    );
    drop((a, b));
    f.env.advance_block();

    assert_eq!(f.holds("trader-0"), [HOLDING - 7]);
    f.refused("trader-0", BarterError::AlreadyListed, |c| {
        c.try_list(Lot {
            token: good,
            amount: 7,
        })
        .unwrap_err()
    });
}

// Two claims for one trader in one block both find the trader's record of whose lot they get,
// but only one can delete it: the other cannot commit. The trader is paid once, and later claims
// find nothing.
#[test]
fn a_claim_pays_once() {
    let traders = ["alice", "bob"].map(String::from);
    let f = Fixture::new(&traders, 1, 5);
    f.list("alice", 0, 10);
    // Bob's lot is more of the same token, so the round could pay Alice twice over: only the
    // claim's own exclusive delete stands in the way.
    f.list("bob", 0, 100);
    f.trade();

    let alice = addr("alice");
    let mut a = f.pending("alice", move |c| {
        c.claim(&alice);
    });
    let mut b = f.pending("bob", move |c| {
        c.claim(&alice);
    });
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(
        conflicts(b.try_commit_transaction()),
        vec![DbConflictCode::ExclusiveLockDenied]
    );
    drop((a, b));
    f.env.advance_block();

    assert_eq!(f.holds("alice"), [HOLDING]);
    f.refused("bob", BarterError::NothingToClaim, |c| {
        c.try_claim(&alice).unwrap_err()
    });
    f.claim("bob");
}

// A trader whose lot moved claims once too, in any later block. Alice and Bob swap, and Alice
// claims Bob's lot. Her own lot is still here, waiting for Bob, but it is not hers to claim: a
// second claim for her finds no record, rather than falling back to the lot she brought.
#[test]
fn a_trader_whose_lot_moved_claims_once() {
    let traders = ["alice", "bob"].map(String::from);
    let f = Fixture::new(&traders, 2, 5);
    f.list("alice", APPLES, 10);
    f.list("bob", BREAD, 20);
    f.env.advance_block();
    f.rank("alice", &["bob"]);
    f.rank("bob", &["alice"]);
    assert_eq!(f.trade().moved, 2);

    let lot = f.claim("alice");
    assert_eq!((lot.token, lot.amount), (f.goods[BREAD], 20));
    f.env.advance_block();

    let alice = addr("alice");
    f.refused("alice", BarterError::NothingToClaim, |c| {
        c.try_claim(&alice).unwrap_err()
    });
    f.env.advance_block();
    let lot = f.claim("bob");
    assert_eq!((lot.token, lot.amount), (f.goods[APPLES], 10));
    f.env.advance_block();
    assert_eq!(f.holds("alice"), [HOLDING - 10, HOLDING + 20]);
    assert_eq!(f.holds("bob"), [HOLDING + 10, HOLDING - 20]);
}

// The round trades once. Two trades in one block cannot both commit, and a later one is refused.
#[test]
fn the_round_trades_once() {
    let traders = ["alice", "bob"].map(String::from);
    let f = Fixture::new(&traders, 1, 5);
    f.list("alice", 0, 1);
    f.list("bob", 0, 2);
    f.env.advance_block_at(ranking_end());

    let mut a = f.pending("alice", |c| {
        c.trade();
    });
    let mut b = f.pending("bob", |c| {
        c.trade();
    });
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(matches!(
        b.try_commit_transaction(),
        TryCommitResult::TxNonDeterministicError(_)
    ));
    drop((a, b));
    f.env.advance_block();

    f.refused("bob", BarterError::AlreadyTraded, |c| {
        c.try_trade().unwrap_err()
    });
}

// Each step has its window. Listing closes first, then ranking, and only then can the round
// trade, until `trade_by`. Nothing can be claimed until the round trades.
#[test]
fn each_step_has_its_window() {
    let traders = ["alice", "bob", "carol"].map(String::from);
    let f = Fixture::new(&traders, 2, 5);
    let lot = |amount| Lot {
        token: f.goods[0],
        amount,
    };
    f.refused("alice", BarterError::InvalidLot, |c| {
        c.try_list(lot(0)).unwrap_err()
    });
    let barter = f.barter;
    f.refused("alice", BarterError::InvalidLot, |c| {
        c.try_list(Lot {
            token: Address::new(barter),
            amount: 1,
        })
        .unwrap_err()
    });
    f.refused("alice", BarterError::NotListed, |c| {
        c.try_rank(Wants::new()).unwrap_err()
    });
    f.list("alice", 0, 1);
    f.list("bob", 1, 1);
    f.env.advance_block();

    let alice = addr("alice");
    let bob = addr("bob");
    let ranking = |wants: &[ContractAddress]| -> Wants { wants.iter().copied().collect() };
    f.refused("alice", BarterError::InvalidWants, |c| {
        c.try_rank(ranking(&[alice])).unwrap_err()
    });
    f.refused("alice", BarterError::InvalidWants, |c| {
        c.try_rank(ranking(&[bob, bob])).unwrap_err()
    });
    f.refused("alice", BarterError::RankingOpen, |c| {
        c.try_trade().unwrap_err()
    });
    f.refused("alice", BarterError::NotSettled, |c| {
        c.try_claim(&alice).unwrap_err()
    });

    // Ranking runs on after listing closes, so everyone can rank the final table.
    f.env.advance_block_at(listing_end());
    f.refused("carol", BarterError::ListingClosed, |c| {
        c.try_list(lot(1)).unwrap_err()
    });
    f.rank("alice", &["bob"]);

    f.env.advance_block_at(ranking_end());
    f.refused("bob", BarterError::RankingClosed, |c| {
        c.try_rank(ranking(&[alice])).unwrap_err()
    });
    f.refused("bob", BarterError::NotSettled, |c| {
        c.try_claim(&bob).unwrap_err()
    });

    f.env.advance_block_at(trade_by());
    f.refused("bob", BarterError::TradingClosed, |c| {
        c.try_trade().unwrap_err()
    });
}

// Nothing can stay stuck. If nobody trades by `trade_by`, nobody can, and every trader takes back
// their own lot. Without a trade there are no records, so the lot itself is what a claim deletes
// exclusively: two claims for Alice in one block cannot both commit, though Bob's lot, of the same
// token, could pay the second.
#[test]
fn a_round_nobody_trades_gives_every_lot_back() {
    let traders = ["alice", "bob"].map(String::from);
    let f = Fixture::new(&traders, 1, 5);
    f.list("alice", APPLES, 10);
    f.list("bob", APPLES, 20);
    f.env.advance_block();
    f.rank("alice", &["bob"]);
    f.rank("bob", &["alice"]);

    f.env.advance_block_at(trade_by());
    let alice = addr("alice");
    let claim = move |c: BarterClient| {
        let lot = c.claim(&alice);
        assert_eq!(lot.amount, 10);
    };
    let mut a = f.pending("alice", claim);
    let mut b = f.pending("bob", claim);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(
        conflicts(b.try_commit_transaction()),
        vec![DbConflictCode::ExclusiveLockDenied]
    );
    drop((a, b));
    f.claim("bob");
    f.env.advance_block();
    assert_eq!(f.holds("alice"), [HOLDING]);
    assert_eq!(f.holds("bob"), [HOLDING]);
}

// A round starts once, on terms anyone could trade on, and holding its reserve.
#[test]
fn terms_are_checked_once() {
    let f = Fixture::new(&names("trader", 1), 1, 5);
    f.refused("organizer", BarterError::AlreadyInitialized, |c| {
        c.try_initialize(f.terms).unwrap_err()
    });

    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    let code = register_mock_contract(&env);
    let good = Terms {
        listing_end: listing_end(),
        ranking_end: ranking_end(),
        trade_by: trade_by(),
        max_traders: 2,
        listing_fee: 0,
        bond: 0,
    };
    let bad = [
        Terms {
            listing_end: start(),
            ..good
        },
        Terms {
            ranking_end: start() + TimeSpan::from_secs(30),
            ..good
        },
        Terms {
            trade_by: ranking_end(),
            ..good
        },
        Terms {
            max_traders: 1,
            ..good
        },
        Terms {
            max_traders: MAX_TRADERS + 1,
            ..good
        },
        Terms {
            listing_fee: -1,
            ..good
        },
        Terms { bond: -1, ..good },
    ];
    for (i, terms) in bad.into_iter().enumerate() {
        env.transact(|tx| {
            tx.call(&addr("organizer")).run(AssertUnwindSafe(|| {
                let nonce = Hash::hash(&("bad", i as u32));
                let barter = deploy_contract(&nonce, code.as_hash());
                let refused = BarterClient::new(&barter).try_initialize(terms);
                assert_eq!(
                    refused.unwrap_err().try_as::<BarterError>(),
                    Some(BarterError::InvalidTerms),
                    "terms {i}"
                );
            }))
        })
        .assert_success();
    }

    // A bond asks for a reserve, which this round was not sent.
    env.transact(|tx| {
        tx.call(&addr("organizer")).run(AssertUnwindSafe(|| {
            let barter = deploy_contract(&sha256_static!("unfunded"), code.as_hash());
            let refused = BarterClient::new(&barter).try_initialize(Terms { bond: 1, ..good });
            assert_eq!(
                refused.unwrap_err().try_as::<BarterError>(),
                Some(BarterError::ReserveTooSmall)
            );
        }))
    })
    .assert_success();
}

// Under the network's storage prices, every entry a trader makes is paid for by their bond, and
// the claim gives the bond back. The round ends holding what it held after it started; each trader
// ends with the native tokens they started with, less the listing fee, which went to the
// organizer.
#[test]
fn bonds_pay_for_traders_storage() {
    let traders = names("trader", 12);
    let f = Fixture::with_storage_cost(&traders, 1, 20, StorageCost::Priced);
    let good = f.goods[0];
    let before = f.native(&f.barter);
    let organizer = f.native(&addr("organizer"));

    for (i, trader) in traders.iter().enumerate() {
        f.call(trader, move |c| {
            c.list(Lot {
                token: good,
                amount: 1 + i as i128,
            })
        });
    }
    f.env.advance_block();
    rank_fully(&f, &traders);
    assert_eq!(f.trade().moved, traders.len() as u32);

    // While the round runs, it holds the bonds it was paid, less what its traders' entries cost:
    // never less than it started with.
    assert!(f.native(&f.barter) >= before);

    claim_everyone(&f, &traders);
    // The round's queue keeps its own deposit once it has been used, a fixed cost for the round.
    let queue = before - f.native(&f.barter);
    assert!((0..=full_ranking_cost(&f.env)).contains(&queue), "{queue}");
    for trader in &traders {
        assert_eq!(f.native(&addr(trader)), NATIVE - FEE);
    }
    assert_eq!(
        f.native(&addr("organizer")),
        organizer + FEE * traders.len() as i128
    );
}

// Every trader ranks the next `MAX_WANTS` traders round the ring: the largest entry a trader can
// store, and a trade in which everyone's lot moves, so everyone stores a record of whose they get.
fn rank_fully(f: &Fixture, traders: &[String]) {
    for (i, trader) in traders.iter().enumerate() {
        let wants: Wants = (1..=cycles::MAX_WANTS)
            .map(|step| addr(&traders[(i + step) % traders.len()]))
            .collect();
        f.call(trader, move |c| c.rank(wants));
    }
    f.env.advance_block();
}

// Claim for every trader, a block at a time, until all are claimed. Returns how many claims landed
// in each block.
fn claim_everyone(f: &Fixture, traders: &[String]) -> Vec<usize> {
    let mut unclaimed: Vec<_> = traders.iter().map(|t| addr(t)).collect();
    let mut per_block = Vec::new();
    while !unclaimed.is_empty() {
        let barter = f.barter;
        let mut landed = 0;
        unclaimed.retain(|trader| {
            let trader = *trader;
            let result = f.env.transact(|tx| {
                tx.call(&addr("anyone"))
                    .run(move || BarterClient::new(&barter).try_claim(&trader).is_ok())
            });
            let claimed = result.is_success() && result.assert_return_as::<bool>();
            landed += usize::from(claimed);
            !claimed
        });
        assert!(landed > 0, "a block in which no claim landed");
        per_block.push(landed);
        f.env.advance_block();
    }
    per_block
}

// A claim refunds its bond before its own deletions pay their deposits back, so a block's claims
// refund out of the round's reserve. When more traders claim in one block than it covers, the rest
// are refused, and land in the next block, once the earlier claims' deposits are back.
#[test]
fn claims_beyond_the_reserve_wait_for_the_next_block() {
    let traders = names("trader", 24);
    let f = Fixture::with_storage_cost(&traders, 1, 30, StorageCost::Priced);
    let good = f.goods[0];
    for (i, trader) in traders.iter().enumerate() {
        f.call(trader, move |c| {
            c.list(Lot {
                token: good,
                amount: 1 + i as i128,
            })
        });
    }
    f.env.advance_block();
    rank_fully(&f, &traders);
    f.trade();

    let per_block = claim_everyone(&f, &traders);
    assert!(per_block.len() > 1, "{per_block:?}");
    assert!(per_block.iter().all(|&n| n >= 6), "{per_block:?}");
}

// The largest round: every seat taken, and every trader ranking as many lots as a ranking holds.
// It trades in one call. `test_rv32.rs` runs the same trade in the RV32 guest, whose memory and
// gas are what bound it.
#[test]
fn the_largest_round_trades_in_one_call() {
    let n = MAX_TRADERS as usize;
    let traders = names("trader", n);
    let f = Fixture::new(&traders, 1, MAX_TRADERS);
    let good = f.goods[0];
    for (i, trader) in traders.iter().enumerate() {
        // RCQ inserts are capped per block, so the crowd lists over two.
        if i == n / 2 {
            f.env.advance_block();
        }
        f.call(trader, move |c| {
            c.list(Lot {
                token: good,
                amount: 1 + i as i128,
            })
        });
    }
    f.env.advance_block();
    for (i, trader) in traders.iter().enumerate() {
        let wants: Wants = (1..=cycles::MAX_WANTS)
            .map(|step| addr(&traders[(i + step * 7) % n]))
            .collect();
        f.call(trader, move |c| c.rank(wants));
    }
    let outcome = f.trade();
    assert_eq!(outcome.traders, MAX_TRADERS);
    assert!(outcome.moved > 0);
}
