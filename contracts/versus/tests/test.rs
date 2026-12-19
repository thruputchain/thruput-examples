use erc20::{ERC20Client, ERC20MetadataClient};
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;
use versus::*;

const PRIZE: i128 = 1_000_000;

// Judging runs for a minute; blocks are a second apart.
const JUDGING: TimeSpan = TimeSpan::from_secs(60);

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn entry(k: u32) -> ContractAddress {
    addr(&format!("entry-{k}"))
}

fn judge(k: u32) -> String {
    format!("judge-{k}")
}

fn seed() -> SHA256Hash {
    SHA256Hash::from([9; 32])
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    versus: ContractAddress,
    currency: ContractAddress,
}

impl Fixture {
    // A contest started at `start()` with `entries` entries and `judges` judges, each giving
    // `votes` verdicts, and the prize split by `weights`. The roster is not sealed yet.
    fn new(entries: u32, judges: u32, votes: u32, weights: &[u32]) -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let organizer = addr("organizer");

        env.advance_block_at(start() - TimeSpan::from_secs(2));
        let mut currency = organizer;
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                ERC20MetadataClient::new(&currency).initialize(&organizer, None, None, Some(0));
                ERC20Client::new(&currency).mint(&organizer, PRIZE);
            }))
        })
        .assert_success();
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));

        // The organizer lets the contest take the prize, and deploys and starts it in one
        // transaction, so nobody can start it first.
        let mut all = [0; MAX_PLACES];
        all[..weights.len()].copy_from_slice(weights);
        let terms = Terms {
            currency: Address::new(currency),
            prize: PRIZE,
            weights: all,
            votes_per_judge: votes,
            end: start() + JUDGING,
        };
        let mut versus = organizer;
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                versus = deploy_contract(&sha256_static!("versus"), code.as_hash());
                ERC20Client::new(&currency).adjust_allowance(&versus, PRIZE);
                VersusClient::new(&versus).initialize(terms);
                for k in 0..entries {
                    VersusClient::new(&versus).add_entry(entry(k));
                }
                for k in 0..judges {
                    VersusClient::new(&versus).add_judge(addr(&judge(k)));
                }
            }))
        })
        .assert_success();
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            versus,
            currency,
        }
    }

    // A contest, sealed and open for judging.
    fn open(entries: u32, judges: u32, votes: u32, weights: &[u32]) -> Self {
        let f = Self::new(entries, judges, votes, weights);
        f.call("organizer", |c| c.seal(seed()));
        f.env.advance_block();
        f
    }

    // Run `f` against the contest as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(VersusClient) -> R) -> TransactResult {
        let versus = self.versus;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(VersusClient::new(&versus))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(VersusClient) + 'static,
    ) -> MockTransactionHandler {
        let versus = self.versus;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(VersusClient::new(&versus))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: VersusError, f: impl FnOnce(VersusClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<VersusError>(), Some(error));
        });
    }

    fn next_matchup(&self, k: u32) -> Option<Matchup> {
        let judge = addr(&judge(k));
        self.call("viewer", move |c| c.next_matchup(judge))
            .assert_return_as::<Option<Matchup>>()
    }

    // Judge `k` gives the verdict `decide` gives on their next matchup. Returns the matchup.
    fn vote(&self, k: u32, decide: impl Fn(u32, u32) -> Verdict) -> Matchup {
        let m = self.next_matchup(k).expect("a matchup");
        let verdict = decide(m.first, m.second);
        self.call(&judge(k), move |c| c.vote(m, verdict));
        m
    }

    // Run `f` in a call frame, where the host answers SHA-256, and return what it returns.
    fn within<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        let out = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sink = std::sync::Arc::clone(&out);
        self.env
            .transact(|tx| {
                tx.call(&addr("tester"))
                    .run(AssertUnwindSafe(move || *sink.lock().unwrap() = Some(f())))
            })
            .assert_success();
        out.lock().unwrap().take().unwrap()
    }

    fn standings(&self) -> Standings {
        self.call("viewer", |c| c.standings())
            .assert_return_as::<Standings>()
    }

    fn contest(&self) -> Contest {
        self.call("viewer", |c| c.contest())
            .assert_return_as::<Contest>()
    }

    // Wait out the judging, and close the contest.
    fn close(&self) -> Standings {
        self.env.advance_block_at(start() + JUDGING);
        let standings = self
            .call("closer", |c| c.close())
            .assert_return_as::<Standings>();
        self.env.advance_block();
        standings
    }

    fn balance(&self, who: &ContractAddress) -> i128 {
        let (currency, who) = (self.currency, *who);
        self.call("viewer", move |_| {
            ERC20Client::new(&currency).get_balance_of(&who)
        })
        .assert_return_as::<i128>()
    }
}

// Terms for a prize split by `weights`, in `currency`.
fn terms(currency: ContractAddress, weights: &[u32]) -> Terms {
    let mut all = [0; MAX_PLACES];
    all[..weights.len()].copy_from_slice(weights);
    Terms {
        currency: Address::new(currency),
        prize: PRIZE,
        weights: all,
        votes_per_judge: 1,
        end: start() + JUDGING,
    }
}

// Every judge prefers the entry with the lower number, and calls entries `tie_below` apart a tie.
fn by_number(tie_below: u32) -> impl Fn(u32, u32) -> Verdict {
    move |first, second| {
        if first.abs_diff(second) < tie_below {
            Verdict::Tie
        } else if first < second {
            Verdict::First
        } else {
            Verdict::Second
        }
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

/////////////////////// A contest /////////////////////////////////////////////////////////////////

// Eight entries, twelve judges with sixteen verdicts each, all preferring lower numbers. The
// standings put the entries in that order, and the close pays 50%, 30% and 20% to the top three.
#[test]
fn a_contest_ranks_the_entries_and_pays_its_places() {
    let f = Fixture::open(8, 12, 16, &[5, 3, 2]);
    for _ in 0..16 {
        for k in 0..12 {
            f.vote(k, by_number(0));
        }
        f.env.advance_block();
    }

    let standings = f.close();
    assert_eq!(standings.verdicts, 12 * 16);
    assert_eq!(standings.order[..8], [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(f.contest().phase, Phase::Closed);
    assert_eq!(f.balance(&entry(0)), PRIZE / 2);
    assert_eq!(f.balance(&entry(1)), PRIZE * 3 / 10);
    assert_eq!(f.balance(&entry(2)), PRIZE / 5);
    assert_eq!(f.balance(&entry(3)), 0);
    assert_eq!(f.balance(&f.versus), 0);
}

// The standings can be read while judging is open, and the close's are the last of them.
#[test]
fn the_standings_are_live_until_the_close() {
    let f = Fixture::open(4, 3, 4, &[1]);
    let before = f.standings();
    assert_eq!(before.verdicts, 0);
    assert!(
        before.ratings[..4]
            .iter()
            .all(|&r| r == colley::RATING_ONE / 2)
    );

    for k in 0..3 {
        f.vote(k, by_number(0));
    }
    f.env.advance_block();
    let during = f.standings();
    assert_eq!(during.verdicts, 3);

    let closed = f.close();
    assert_eq!(closed, during);
    assert_eq!(f.standings(), closed);
}

/////////////////////// Concurrency ////////////////////////////////////////////////////////////////

// Every judge's verdict lands in the same block: a verdict only adds to cells, and additions
// merge. Many land on the same cell.
#[test]
fn every_judge_votes_in_one_block() {
    let judges = 64;
    let f = Fixture::open(3, judges, 1, &[1]);
    let decide = by_number(0);
    let mut txs = Vec::new();
    for k in 0..judges {
        let m = f.next_matchup(k).unwrap();
        let verdict = decide(m.first, m.second);
        txs.push(f.pending(&judge(k), move |c| c.vote(m, verdict)));
    }
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();

    assert_eq!(f.standings().verdicts, judges);
    let points = |w: u32, l: u32| {
        f.call("viewer", move |c| c.points(w, l))
            .assert_return_as::<u32>()
    };
    // Three entries make three pairs, so 64 verdicts pile onto three cells.
    assert_eq!(points(0, 1) + points(0, 2) + points(1, 2), 2 * judges);
}

// A judge's two verdicts in one block would both read the same step, name the same matchup, and
// write the same next step. Equal writes do not conflict; the exclusive lock on the step does, so
// one lands, and the judge has voted once.
#[test]
fn a_judge_votes_once_a_block() {
    let f = Fixture::open(5, 1, 4, &[1]);
    let m = f.next_matchup(0).unwrap();
    let mut first = f.pending(&judge(0), move |c| c.vote(m, Verdict::First));
    let mut again = f.pending(&judge(0), move |c| c.vote(m, Verdict::First));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(again.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, again));
    f.env.advance_block();

    assert_eq!(f.standings().verdicts, 1);
    let judge0 = addr(&judge(0));
    let given = f
        .call("viewer", move |c| c.judge(judge0))
        .assert_return_as::<Option<u32>>();
    assert_eq!(given, Some(1));
}

// Two closes in one block would both find the contest open and write the same standings. The
// exclusive lock lets one land, so the prize is paid once.
#[test]
fn two_closes_in_one_block_pay_once() {
    let f = Fixture::open(4, 2, 2, &[1]);
    f.vote(0, by_number(0));
    f.env.advance_block_at(start() + JUDGING);
    let mut one = f.pending("closer", |c| {
        c.close();
    });
    let mut two = f.pending("other", |c| {
        c.close();
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();

    let paid: i128 = (0..4).map(|k| f.balance(&entry(k))).sum();
    assert_eq!(paid, PRIZE);
    f.refused("other", VersusError::WrongPhase, |c| {
        c.try_close().unwrap_err()
    });
}

// The same verdicts, given in a different order across blocks, close with the same standings, to
// the last bit: the ratings are a function of the table, and the table is a sum.
#[test]
fn the_order_of_the_verdicts_does_not_matter() {
    let judges = 10;
    let decide = by_number(2);
    let run = |order: &[u32]| {
        let f = Fixture::open(6, judges, 3, &[1]);
        for _ in 0..3 {
            for &k in order {
                f.vote(k, &decide);
                f.env.advance_block();
            }
        }
        f.close()
    };
    let forward: Vec<u32> = (0..judges).collect();
    let backward: Vec<u32> = (0..judges).rev().collect();
    let shuffled = [3, 7, 0, 9, 1, 5, 8, 2, 6, 4];
    let standings = run(&forward);
    assert_eq!(run(&backward), standings);
    assert_eq!(run(&shuffled), standings);
}

/////////////////////// Matchups //////////////////////////////////////////////////////////////////

// A judge cannot pick their pair: a verdict on any pair but their next matchup, or on it shown the
// other way round, or for another step, is refused.
#[test]
fn a_judge_cannot_pick_their_pair() {
    let f = Fixture::open(6, 1, 4, &[1]);
    let m = f.next_matchup(0).unwrap();
    let other = (0..6).find(|&e| e != m.first && e != m.second).unwrap();
    for wrong in [
        Matchup { second: other, ..m },
        Matchup {
            first: m.second,
            second: m.first,
            ..m
        },
        Matchup { step: 1, ..m },
    ] {
        f.refused(&judge(0), VersusError::NotYourMatchup, move |c| {
            c.try_vote(wrong, Verdict::First).unwrap_err()
        });
    }
    f.call(&judge(0), move |c| c.vote(m, Verdict::Tie));
    f.env.advance_block();
    assert_eq!(f.next_matchup(0).unwrap().step, 1);
}

// A judge's retry, landing in a later block after the verdict it repeats, is refused, even when
// the judge's next matchup is the same pair shown the same way. With two entries, every matchup is
// the one pair, so this judge's first two are alike half the time.
#[test]
fn a_retry_in_a_later_block_is_refused() {
    let f = Fixture::open(2, 8, 4, &[1]);
    let (k, m) = f.within(|| {
        (0..8)
            .map(|k| (k, matchup(&seed(), &addr(&judge(k)), 0, 2)))
            .find(|(k, m)| {
                let next = matchup(&seed(), &addr(&judge(*k)), 1, 2);
                (next.first, next.second) == (m.first, m.second)
            })
            .unwrap()
    });
    f.call(&judge(k), move |c| c.vote(m, Verdict::First));
    f.env.advance_block();

    let next = f.next_matchup(k).unwrap();
    assert_eq!((next.step, next.first, next.second), (1, m.first, m.second));
    f.refused(&judge(k), VersusError::NotYourMatchup, move |c| {
        c.try_vote(m, Verdict::First).unwrap_err()
    });
    f.env.advance_block();
    assert_eq!(f.standings().verdicts, 1);
}

// Matchups cover every pair alike, and show each side first about half the time.
#[test]
fn matchups_cover_every_pair_alike() {
    let entries = 8u32;
    let draws = 28_000u32;
    let f = Fixture::new(2, 1, 1, &[1]);
    let (counts, first_lower) = f.within(move || {
        let mut counts = [[0u32; 8]; 8];
        let mut first_lower = 0u32;
        for d in 0..draws {
            let judge = addr(&judge(d / 100));
            let m = matchup(&seed(), &judge, d % 100, entries);
            assert!(m.first != m.second && m.first < entries && m.second < entries);
            counts[m.first.min(m.second) as usize][m.first.max(m.second) as usize] += 1;
            first_lower += u32::from(m.first < m.second);
        }
        (counts, first_lower)
    });

    // 28 pairs, 1,000 draws each on average. Each count is within five standard deviations.
    for (a, row) in counts.iter().enumerate() {
        for (b, &count) in row.iter().enumerate().skip(a + 1) {
            assert!((850..=1150).contains(&count), "pair ({a}, {b}): {count}");
        }
    }
    assert!((13_600..=14_400).contains(&first_lower), "{first_lower}");
}

/////////////////////// Rules ///////////////////////////////////////////////////////////////////////

#[test]
fn only_judges_vote_and_only_as_many_times_as_they_have() {
    let f = Fixture::open(4, 1, 2, &[1]);
    let m = f.next_matchup(0).unwrap();
    f.refused("stranger", VersusError::NotAJudge, move |c| {
        c.try_vote(m, Verdict::First).unwrap_err()
    });
    f.vote(0, by_number(0));
    f.env.advance_block();
    f.vote(0, by_number(0));
    f.env.advance_block();
    assert_eq!(f.next_matchup(0), None);
    f.refused(&judge(0), VersusError::NoVotesLeft, |c| {
        c.try_vote(
            Matchup {
                step: 0,
                first: 0,
                second: 1,
            },
            Verdict::First,
        )
        .unwrap_err()
    });
}

#[test]
fn judging_ends_at_the_end() {
    let f = Fixture::open(4, 1, 2, &[1]);
    let m = f.next_matchup(0).unwrap();
    f.refused("closer", VersusError::NotEnded, |c| {
        c.try_close().unwrap_err()
    });
    f.env.advance_block_at(start() + JUDGING);
    assert_eq!(f.next_matchup(0), None);
    f.refused(&judge(0), VersusError::Ended, move |c| {
        c.try_vote(m, Verdict::First).unwrap_err()
    });
}

// Only the organizer sets the roster, and only before sealing it. Judging opens only once it is
// sealed.
#[test]
fn the_roster_is_the_organizers_until_sealed() {
    let f = Fixture::new(3, 1, 2, &[1]);
    f.refused("stranger", VersusError::NotOrganizer, |c| {
        c.try_add_entry(entry(9)).unwrap_err()
    });
    f.refused("stranger", VersusError::NotOrganizer, |c| {
        c.try_seal(seed()).unwrap_err()
    });
    f.refused("organizer", VersusError::AlreadyAJudge, |c| {
        c.try_add_judge(addr(&judge(0))).unwrap_err()
    });
    assert_eq!(f.next_matchup(0), None);
    f.refused(&judge(0), VersusError::WrongPhase, |c| {
        c.try_vote(
            Matchup {
                step: 0,
                first: 0,
                second: 1,
            },
            Verdict::First,
        )
        .unwrap_err()
    });

    f.call("organizer", |c| c.seal(seed()));
    f.env.advance_block();
    f.refused("organizer", VersusError::WrongPhase, |c| {
        c.try_add_entry(entry(9)).unwrap_err()
    });
    f.refused("organizer", VersusError::WrongPhase, |c| {
        c.try_add_judge(addr("late")).unwrap_err()
    });
    f.refused("organizer", VersusError::WrongPhase, |c| {
        c.try_cancel().unwrap_err()
    });
    assert!(f.next_matchup(0).is_some());
}

#[test]
fn a_roster_needs_two_entries_and_a_judge() {
    let f = Fixture::new(1, 1, 2, &[1]);
    f.refused("organizer", VersusError::RosterTooSmall, |c| {
        c.try_seal(seed()).unwrap_err()
    });
    let f = Fixture::new(2, 0, 2, &[1]);
    f.refused("organizer", VersusError::RosterTooSmall, |c| {
        c.try_seal(seed()).unwrap_err()
    });
}

#[test]
fn the_organizer_can_call_it_off_before_sealing() {
    let f = Fixture::new(3, 2, 2, &[1]);
    let organizer = addr("organizer");
    assert_eq!(f.balance(&organizer), 0);
    f.call("organizer", |c| c.cancel());
    f.env.advance_block();
    assert_eq!(f.balance(&organizer), PRIZE);
    assert_eq!(f.contest().phase, Phase::Cancelled);
    f.refused("organizer", VersusError::WrongPhase, |c| {
        c.try_seal(seed()).unwrap_err()
    });
}

/////////////////////// Ties and prizes ///////////////////////////////////////////////////////////

// With no verdicts, every entry ties, and they share all the places equally.
#[test]
fn entries_nobody_judged_share_the_prize() {
    let f = Fixture::open(4, 1, 2, &[1]);
    let standings = f.close();
    assert_eq!(standings.verdicts, 0);
    for k in 0..4 {
        assert_eq!(f.balance(&entry(k)), PRIZE / 4);
    }
}

// When every verdict is a tie, every entry's record is even, and every rating is 1/2 exactly,
// whoever met whom. So all four tie, and share all four places: a quarter each.
#[test]
fn entries_that_tie_every_verdict_share_every_place() {
    let f = Fixture::open(4, 6, 6, &[4, 3, 2, 1]);
    for _ in 0..6 {
        for k in 0..6 {
            f.vote(k, |_, _| Verdict::Tie);
        }
        f.env.advance_block();
    }
    let standings = f.close();
    assert_eq!(standings.verdicts, 36);
    assert_eq!(standings.steps, 0);
    for k in 0..4 {
        assert_eq!(standings.ratings[k], colley::RATING_ONE / 2);
        assert_eq!(f.balance(&entry(k as u32)), PRIZE / 4);
    }
}

// Tied entries share what the places they span are worth. Entries 0 and 2 tie for first and
// second, and 1 and 3 for third and fourth: with 4, 3, 2 and 1 tenths, the first two get 3.5
// tenths each and the others 1.5.
#[test]
fn tied_entries_share_the_places_they_span() {
    let f = Fixture::new(2, 1, 1, &[1]);
    let high = 3 * colley::RATING_ONE / 4;
    let low = colley::RATING_ONE / 4;
    let mut values = [0; colley::MAX_ENTRIES];
    values[..4].copy_from_slice(&[high, low, high, low]);
    let ratings = colley::Ratings { values, steps: 0 };
    let standings = standings(&ratings, 4, 0);
    assert_eq!(standings.order[..4], [0, 2, 1, 3]);
    assert_eq!(standings.place[..4], [0, 2, 0, 2]);

    let terms = terms(f.currency, &[4, 3, 2, 1]);
    let prizes = f.within(move || prizes(&terms, 4, &standings));
    assert_eq!(prizes[..4], [350_000, 150_000, 350_000, 150_000]);
    assert!(prizes[4..].iter().all(|&p| p == 0));
}

// Entries 0 and 2 both have an exact Colley rating of 5/8: 0 won its one verdict, and 2 won two
// and tied one against an entry that met nobody else. Their records are not mirror images, and
// the solver's rounding leaves them a bit apart. They still tie, and share first place.
#[test]
fn equal_ratings_that_round_apart_still_tie() {
    let f = Fixture::new(2, 1, 1, &[1]);
    let ratings = f.within(|| {
        let mut table = colley::Table::new(4);
        table.add(0, 1, 2);
        table.add(2, 3, 5);
        table.add(3, 2, 1);
        table.ratings()
    });
    let five_eighths = 5 * colley::RATING_ONE / 8;
    assert_ne!(ratings.values[0], ratings.values[2]);
    for entry in [0, 2] {
        assert!((ratings.values[entry] - five_eighths).abs() <= 1 << 8);
    }

    let standings = standings(&ratings, 4, 4);
    assert_eq!(standings.order[..2], [0, 2]);
    assert_eq!(standings.place[..4], [0, 2, 0, 2]);
    let terms = terms(f.currency, &[1]);
    let prizes = f.within(move || prizes(&terms, 4, &standings));
    assert_eq!(prizes[..4], [PRIZE / 2, 0, PRIZE / 2, 0]);
}

// What rounding leaves of the prize goes back to the organizer.
#[test]
fn rounding_goes_back_to_the_organizer() {
    let f = Fixture::open(3, 1, 1, &[1]);
    let standings = f.close();
    assert_eq!(standings.verdicts, 0);
    let each = PRIZE / 3;
    for k in 0..3 {
        assert_eq!(f.balance(&entry(k)), each);
    }
    assert_eq!(f.balance(&addr("organizer")), PRIZE - 3 * each);
}

#[test]
fn terms_must_make_sense() {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let good = Terms {
        currency: Address::new(addr("currency")),
        prize: PRIZE,
        weights: [1, 0, 0, 0, 0, 0, 0, 0],
        votes_per_judge: 4,
        end: start() + JUDGING,
    };
    env.advance_block_at(start());
    let bad = [
        Terms { prize: 0, ..good },
        Terms {
            weights: [0; MAX_PLACES],
            ..good
        },
        Terms {
            votes_per_judge: 0,
            ..good
        },
        Terms {
            votes_per_judge: MAX_VOTES_PER_JUDGE + 1,
            ..good
        },
        Terms {
            end: start(),
            ..good
        },
        Terms {
            currency: Address::new(ContractAddress::default()),
            ..good
        },
    ];
    for (i, terms) in bad.into_iter().enumerate() {
        env.transact(|tx| {
            tx.call(&addr(&format!("organizer-{i}")))
                .run(AssertUnwindSafe(|| {
                    let versus = deploy_contract(&sha256_static!("versus"), code.as_hash());
                    let refused = VersusClient::new(&versus)
                        .try_initialize(terms)
                        .unwrap_err();
                    assert_eq!(
                        refused.try_as::<VersusError>(),
                        Some(VersusError::InvalidTerms)
                    );
                }))
        })
        .assert_success();
    }
}
