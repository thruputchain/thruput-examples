//! The round, natively: its lifecycle, what lands in one block, the tally, and what callers pay.

use equal_shares::mes::MAX_PROJECTS;
use equal_shares::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// What each person starts with, of the currency and of the stake token.
const HOLDING: i128 = 1_000_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

// How long a round stays open.
const OPEN_FOR: TimeSpan = TimeSpan::from_secs(3_600);

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}{i}")).collect()
}

// The address project `index` pays.
fn recipient(index: usize) -> ContractAddress {
    addr(&format!("project{index}"))
}

// A ballot approving `projects`.
fn ballot(projects: &[usize]) -> u32 {
    projects.iter().map(|project| 1 << project).sum()
}

fn project(index: usize, cost: i128) -> Project {
    Project {
        name: format!("Project {index}").as_str().try_into().unwrap(),
        recipient: recipient(index),
        cost,
    }
}

fn projects(costs: &[i128]) -> Projects {
    let projects: Vec<Project> = costs
        .iter()
        .enumerate()
        .map(|(index, &cost)| project(index, cost))
        .collect();
    projects.try_into().unwrap()
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every call that stores something paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

// Whether voters stake a token of their own, as in most of these tests, or the currency itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stake {
    OwnToken,
    Currency,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    round: ContractAddress,
    currency: ContractAddress,
    stake_token: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(costs: &[i128], people: &[&str]) -> Self {
        Self::with(Storage::Free, Stake::OwnToken, costs, people)
    }

    // A round started at `start()` on projects costing `costs`. Each of `people` holds the
    // currency and the stake token, and grants the round allowances on them and, under priced
    // storage, on the native token for the item fee.
    fn with(storage: Storage, stake: Stake, costs: &[i128], people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The tokens, a block before the round starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut tokens = (founder, founder);
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                let deploy = |name: &'static [u8]| {
                    let token = deploy_contract(&crypto::sha256(name), token_code.as_hash());
                    if storage == Storage::Priced {
                        native.transfer(&token, NATIVE / 10);
                    }
                    ERC20MetadataClient::new(&token).initialize(&founder, None, None, Some(0));
                    for holder in &holders {
                        ERC20Client::new(&token).mint(holder, HOLDING);
                    }
                    token
                };
                let currency = deploy(b"currency");
                let stake_token = match stake {
                    Stake::OwnToken => deploy(b"stake"),
                    Stake::Currency => currency,
                };
                tokens = (currency, stake_token);
            }))
        })
        .assert_success();
        let (currency, stake_token) = tokens;

        let terms = Terms {
            currency: Address::new(currency),
            stake_token: Address::new(stake_token),
            closes: start() + OPEN_FOR,
            item_fee,
        };

        // Deploy and start the round in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut round = founder;
        let listed = projects(costs);
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                round = deploy_contract(&sha256_static!("round"), code.as_hash());
                if storage == Storage::Priced {
                    // For the round's own items, with room to spare.
                    native.transfer(&round, NATIVE / 100);
                }
                RoundClient::new(&round).initialize(terms, listed);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let (who, round) = (*who, round);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&round, 2 * HOLDING);
                    if stake_token != currency {
                        ERC20Client::new(&stake_token).adjust_allowance(&round, HOLDING);
                    }
                    if item_fee > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&round, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            round,
            currency,
            stake_token,
            terms,
        }
    }

    // Run `f` against the round as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(RoundClient) -> R) -> TransactResult {
        let round = self.round;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(RoundClient::new(&round))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(RoundClient) + 'static,
    ) -> MockTransactionHandler {
        let round = self.round;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(RoundClient::new(&round))))
            .assert_success();
        tx
    }

    // Commit every one of `txs`, which must all land in one block, and start the next.
    fn land(&self, txs: Vec<MockTransactionHandler>) {
        for mut tx in txs {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        self.env.advance_block();
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: EqualSharesError,
        f: impl FnOnce(RoundClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<EqualSharesError>(), Some(error));
        });
    }

    fn view<R: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce(RoundClient) -> R) -> R {
        self.call("viewer", f).assert_return_as::<R>()
    }

    fn fund(&self, funder: &str, amount: i128) {
        self.call(funder, move |c| c.fund(amount));
        self.env.advance_block();
    }

    fn vote(&self, voter: &str, ballot: u32, stake: i128) -> Vote {
        let vote = self
            .call(voter, move |c| c.vote(ballot, stake))
            .assert_return_as::<Vote>();
        self.env.advance_block();
        vote
    }

    fn withdraw(&self, voter: &str) -> i128 {
        let stake = self
            .call(voter, |c| c.withdraw())
            .assert_return_as::<i128>();
        self.env.advance_block();
        stake
    }

    // Move to the block the round closes in.
    fn close(&self) {
        self.env.advance_block_at(self.terms.closes);
    }

    fn tally(&self) -> Outcome {
        let outcome = self
            .call("teller", |c| c.tally())
            .assert_return_as::<Outcome>();
        self.env.advance_block();
        outcome
    }

    fn refund(&self, funder: &str) -> i128 {
        let amount = self.call(funder, |c| c.refund()).assert_return_as::<i128>();
        self.env.advance_block();
        amount
    }

    fn stake_behind(&self, ballot: u32) -> i128 {
        self.view(move |c| c.stake_behind(ballot))
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    fn currency_of(&self, holder: &ContractAddress) -> i128 {
        self.balance(&self.currency, holder)
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }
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

/////////////////////// Starting //////////////////////////////////////////////////////////////////

#[test]
fn a_round_starts_once_on_terms_it_can_run() {
    let f = Fixture::new(&[100, 200], &[]);
    let (terms, listed) = (f.terms, projects(&[100]));
    f.refused("founder", EqualSharesError::AlreadyInitialized, move |c| {
        c.try_initialize(terms, listed).unwrap_err()
    });
    assert_eq!(f.view(|c| c.projects()), projects(&[100, 200]));

    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    let code = register_mock_contract(&env);
    let nonce = std::cell::Cell::new(0u64);
    let good = Terms {
        currency: Address::new(addr("currency")),
        stake_token: Address::new(addr("stake")),
        closes: start() + OPEN_FOR,
        item_fee: 0,
    };
    let refused = |terms: Terms, listed: Projects, error: EqualSharesError| {
        env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                nonce.set(nonce.get() + 1);
                let salt = crypto::sha256(&nonce.get().to_be_bytes());
                let round = deploy_contract(&salt, code.as_hash());
                let refused = RoundClient::new(&round)
                    .try_initialize(terms, listed)
                    .unwrap_err();
                assert_eq!(refused.try_as::<EqualSharesError>(), Some(error));
            }))
        })
        .assert_success();
    };

    for token in [ContractAddress::default(), ADDRESS_NATIVE_TOKEN] {
        let currency = Address::new(token);
        refused(
            Terms { currency, ..good },
            projects(&[1]),
            EqualSharesError::InvalidTerms,
        );
        let stake_token = Address::new(token);
        refused(
            Terms {
                stake_token,
                ..good
            },
            projects(&[1]),
            EqualSharesError::InvalidTerms,
        );
    }
    refused(
        Terms {
            closes: start(),
            ..good
        },
        projects(&[1]),
        EqualSharesError::InvalidTerms,
    );
    refused(
        Terms {
            item_fee: -1,
            ..good
        },
        projects(&[1]),
        EqualSharesError::InvalidTerms,
    );

    refused(good, projects(&[]), EqualSharesError::InvalidProjects);
    refused(good, projects(&[100, 0]), EqualSharesError::InvalidProjects);
    refused(
        good,
        projects(&[100, -5]),
        EqualSharesError::InvalidProjects,
    );
    let mut nameless = project(0, 100);
    nameless.name = "  ".try_into().unwrap();
    refused(
        good,
        vec![nameless].try_into().unwrap(),
        EqualSharesError::InvalidProjects,
    );
    let mut unpaid = project(0, 100);
    unpaid.recipient = ContractAddress::default();
    refused(
        good,
        vec![unpaid].try_into().unwrap(),
        EqualSharesError::InvalidProjects,
    );
}

/////////////////////// Funding and voting ////////////////////////////////////////////////////////

// Twenty funders add to the budget in one block. Each adds, and additions merge: all twenty land.
#[test]
fn a_crowd_funds_the_budget_in_one_block() {
    let crowd = names("funder", 20);
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&[100], &people);

    let txs = crowd
        .iter()
        .enumerate()
        .map(|(n, funder)| f.pending(funder, move |c| c.fund(n as i128 + 1)))
        .collect();
    f.land(txs);

    assert_eq!(f.view(|c| c.budget()), (1..=20).sum::<i128>());
    assert_eq!(f.view(|c| c.contribution(addr("funder19"))), 20);
    assert_eq!(f.currency_of(&f.round), (1..=20).sum::<i128>());
}

// Thirty voters vote in one block: ten on each of three ballots, two of which share a project.
// A vote adds its stake to its ballot's counter, and additions merge: all thirty land.
#[test]
fn a_crowd_votes_in_one_block() {
    let crowd = names("voter", 30);
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&[100, 100, 100], &people);
    let ballots = [ballot(&[0]), ballot(&[0, 1]), ballot(&[2])];

    let txs = crowd
        .iter()
        .enumerate()
        .map(|(n, voter)| {
            let ballot = ballots[n % 3];
            f.pending(voter, move |c| {
                c.vote(ballot, 10);
            })
        })
        .collect();
    f.land(txs);

    for ballot in ballots {
        assert_eq!(f.stake_behind(ballot), 100);
    }
    let approvals: Vec<i128> = f.view(|c| c.approvals()).into();
    assert_eq!(approvals, [200, 100, 100]);
    assert_eq!(f.balance(&f.stake_token, &f.round), 300);
}

// All a voter's stake stands behind their latest ballot. Voting again moves it, and may add to it.
#[test]
fn voting_again_moves_the_stake() {
    let f = Fixture::new(&[100, 100, 100], &["alice"]);
    let first = f.vote("alice", ballot(&[0, 1]), 40);
    assert_eq!(
        first,
        Vote {
            ballot: 3,
            stake: 40
        }
    );

    let moved = f.vote("alice", ballot(&[2]), 0);
    assert_eq!(
        moved,
        Vote {
            ballot: 4,
            stake: 40
        }
    );
    assert_eq!(f.stake_behind(ballot(&[0, 1])), 0);
    assert_eq!(f.stake_behind(ballot(&[2])), 40);

    let added = f.vote("alice", ballot(&[2]), 5);
    assert_eq!(
        added,
        Vote {
            ballot: 4,
            stake: 45
        }
    );
    assert_eq!(f.stake_behind(ballot(&[2])), 45);
    assert_eq!(f.view(|c| c.vote_of(addr("alice"))), Some(added));
    assert_eq!(f.balance(&f.stake_token, &addr("alice")), HOLDING - 45);
}

// Alice sends the same vote twice, in two transactions that land in one block: both move her
// stake from project 0's ballot to project 1's. Both read her stake behind ballot 0 and move it,
// and they write the same vote, and identical writes do not conflict. If both landed, they would
// move her stake twice, and take Bob's with it. Her vote is written exclusively, so only one lands.
#[test]
fn two_votes_by_one_voter_in_one_block_conflict() {
    let f = Fixture::new(&[100, 100], &["alice", "bob"]);
    f.vote("alice", ballot(&[0]), 10);
    f.vote("bob", ballot(&[0]), 10);

    let mut first = f.pending("alice", |c| {
        c.vote(ballot(&[1]), 0);
    });
    let mut second = f.pending("alice", |c| {
        c.vote(ballot(&[1]), 0);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();

    assert_eq!(f.stake_behind(ballot(&[0])), 10);
    assert_eq!(f.stake_behind(ballot(&[1])), 10);
}

#[test]
fn a_ballot_is_a_set_of_the_rounds_projects() {
    let f = Fixture::new(&[100, 100], &["alice"]);
    for ballot in [0, 4, 1 << 31] {
        f.refused("alice", EqualSharesError::InvalidBallot, move |c| {
            c.try_vote(ballot, 10).unwrap_err()
        });
    }
    f.refused("alice", EqualSharesError::InvalidAmount, |c| {
        c.try_vote(1, 0).unwrap_err()
    });
    f.refused("alice", EqualSharesError::InvalidAmount, |c| {
        c.try_vote(1, -1).unwrap_err()
    });
    f.refused("alice", EqualSharesError::InvalidAmount, |c| {
        c.try_fund(0).unwrap_err()
    });
    assert_eq!(
        f.vote("alice", 3, 1),
        Vote {
            ballot: 3,
            stake: 1
        }
    );
}

// Once the round closes nobody funds or votes, and until it is tallied nobody withdraws: the
// tally counts the stakes and the budget as they stood at the close.
#[test]
fn the_round_closes_for_funding_voting_and_withdrawing() {
    let f = Fixture::new(&[100], &["alice", "bob"]);
    f.vote("alice", 1, 10);
    f.close();
    f.refused("bob", EqualSharesError::Closed, |c| {
        c.try_fund(5).unwrap_err()
    });
    f.refused("bob", EqualSharesError::Closed, |c| {
        c.try_vote(1, 5).unwrap_err()
    });
    f.refused("alice", EqualSharesError::Closed, |c| {
        c.try_vote(1, 5).unwrap_err()
    });
    f.refused("alice", EqualSharesError::Counting, |c| {
        c.try_withdraw().unwrap_err()
    });
}

// Before the close a voter may take their stake back, and their vote with it. After the tally
// every voter takes their stake back.
#[test]
fn voters_take_their_stake_back() {
    let f = Fixture::new(&[100], &["alice", "bob"]);
    f.vote("alice", 1, 10);
    f.vote("bob", 1, 30);
    assert_eq!(f.withdraw("alice"), 10);
    assert_eq!(f.stake_behind(1), 30);
    assert_eq!(f.view(|c| c.vote_of(addr("alice"))), None);
    f.refused("alice", EqualSharesError::NoVote, |c| {
        c.try_withdraw().unwrap_err()
    });

    f.close();
    f.tally();
    assert_eq!(f.withdraw("bob"), 30);
    assert_eq!(f.balance(&f.stake_token, &addr("alice")), HOLDING);
    assert_eq!(f.balance(&f.stake_token, &addr("bob")), HOLDING);
    assert_eq!(f.balance(&f.stake_token, &f.round), 0);
}

// Alice withdraws twice, in two transactions that land in one block after the tally. Both find
// her stake and delete her vote; if both landed, the second would pay her out of Bob's stake. Her
// vote is deleted exclusively, so only one lands.
#[test]
fn two_withdrawals_by_one_voter_in_one_block_conflict() {
    let f = Fixture::new(&[100], &["alice", "bob"]);
    f.vote("alice", 1, 10);
    f.vote("bob", 1, 10);
    f.close();
    f.tally();

    let mut first = f.pending("alice", |c| {
        c.withdraw();
    });
    let mut second = f.pending("alice", |c| {
        c.withdraw();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();

    assert_eq!(f.balance(&f.stake_token, &addr("alice")), HOLDING);
    assert_eq!(f.withdraw("bob"), 10);
}

/////////////////////// The tally /////////////////////////////////////////////////////////////////

// Ten projects of 100 each, and a budget of 1,000. Voters with 51% of the stake approve projects
// 0 to 5, and voters with 49% approve 6 to 9.
//
// Approval voting would fund the majority's six first. Equal shares gives the majority a share of
// 510, which buys five of its projects, and the minority 490, which buys four of theirs. The 100
// left over goes back to the funders.
#[test]
fn a_majority_spends_only_its_share() {
    let majority = names("majority", 3);
    let minority = names("minority", 7);
    let people: Vec<&str> = majority
        .iter()
        .chain(&minority)
        .map(String::as_str)
        .chain(["funder"])
        .collect();
    let f = Fixture::new(&[100; MAX_PROJECTS], &people);
    f.fund("funder", 1_000);
    for voter in &majority {
        f.vote(voter, ballot(&[0, 1, 2, 3, 4, 5]), 17);
    }
    for voter in &minority {
        f.vote(voter, ballot(&[6, 7, 8, 9]), 7);
    }
    f.close();
    let outcome = f.tally();

    let order: Vec<u32> = outcome.order.clone().into();
    assert_eq!(order, [0, 1, 2, 3, 4, 6, 7, 8, 9]);
    assert_eq!(outcome.funded, 0b11_1101_1111);
    assert_eq!(
        (outcome.budget, outcome.spent, outcome.stake),
        (1_000, 900, 100)
    );
    for project in 0..MAX_PROJECTS {
        let paid = if project == 5 { 0 } else { 100 };
        assert_eq!(f.currency_of(&recipient(project)), paid);
    }
    assert_eq!(f.view(|c| c.outcome()), Some(outcome));

    assert_eq!(f.refund("funder"), 100);
    assert_eq!(f.currency_of(&f.round), 0);
}

// Splitting a stake between addresses that cast the same ballot changes nothing: their stake lands
// on the same counter. Here one whale, and then ten minnows with a tenth each, vote against a
// rival, and buy exactly the same projects.
#[test]
fn splitting_a_stake_changes_nothing() {
    let minnows = names("minnow", 10);
    let tally = |whales: &[(&str, i128)]| {
        let mut people: Vec<&str> = whales.iter().map(|(who, _)| *who).collect();
        people.extend(["rival", "funder"]);
        let f = Fixture::new(&[300, 300, 200, 250], &people);
        f.fund("funder", 900);
        f.vote("rival", ballot(&[2, 3]), 400);
        for &(who, stake) in whales {
            f.vote(who, ballot(&[0, 1, 2]), stake);
        }
        f.close();
        f.tally()
    };
    let whole = tally(&[("whale", 500)]);
    let split: Vec<(&str, i128)> = minnows.iter().map(|m| (m.as_str(), 50)).collect();
    assert_eq!(tally(&split), whole);
    // The cheap project both approve goes first. Then the whale's share buys one of its two dear
    // projects, and the rival's buys its own.
    let order: Vec<u32> = whole.order.into();
    assert_eq!(order, [2, 0, 3]);
}

// Nobody tallies before the round closes, and the tally runs once. Two tallies in one block write
// the same outcome, and identical writes do not conflict: if both landed, the budget would pay the
// project twice. The outcome is written exclusively, so only one lands.
#[test]
fn the_tally_runs_once_after_the_close() {
    let f = Fixture::new(&[100], &["alice", "funder"]);
    f.fund("funder", 300);
    f.vote("alice", 1, 10);
    f.refused("teller", EqualSharesError::StillOpen, |c| {
        c.try_tally().unwrap_err()
    });
    f.refused("funder", EqualSharesError::NotTallied, |c| {
        c.try_refund().unwrap_err()
    });
    f.close();

    let mut first = f.pending("teller", |c| {
        c.tally();
    });
    let mut second = f.pending("other", |c| {
        c.tally();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();

    assert_eq!(f.currency_of(&recipient(0)), 100);
    f.refused("teller", EqualSharesError::AlreadyTallied, |c| {
        c.try_tally().unwrap_err()
    });
    assert_eq!(f.refund("funder"), 200);
}

// A round nobody voted in buys nothing, and gives every funder back all they put in.
#[test]
fn a_round_nobody_voted_in_refunds_everything() {
    let f = Fixture::new(&[100], &["ann", "ben"]);
    f.fund("ann", 30);
    f.fund("ben", 70);
    f.close();
    let outcome = f.tally();
    assert_eq!((outcome.funded, outcome.spent), (0, 0));
    assert_eq!(f.refund("ann"), 30);
    assert_eq!(f.refund("ben"), 70);
}

/////////////////////// Refunds ///////////////////////////////////////////////////////////////////

// What the tally does not spend goes back to the funders, in proportion to what they put in,
// rounded down. Each is refunded once.
#[test]
fn funders_share_what_was_not_spent() {
    let f = Fixture::new(&[70, 1_000], &["ann", "ben", "cat", "voter"]);
    f.fund("ann", 10);
    f.fund("ben", 30);
    f.fund("cat", 60);
    f.vote("voter", ballot(&[0, 1]), 1);
    f.close();
    let outcome = f.tally();
    assert_eq!((outcome.budget, outcome.spent), (100, 70));

    // 30 left over: 3, 9 and 18.
    assert_eq!(f.refund("ann"), 3);
    assert_eq!(f.refund("ben"), 9);
    assert_eq!(f.refund("cat"), 18);
    assert_eq!(f.currency_of(&f.round), 0);
    f.refused("ann", EqualSharesError::NothingToRefund, |c| {
        c.try_refund().unwrap_err()
    });
    f.refused("voter", EqualSharesError::NothingToRefund, |c| {
        c.try_refund().unwrap_err()
    });
}

// Ann sends two refunds that land in one block. Each takes her whole contribution away from what
// the block started with, so only one fits.
#[test]
fn two_refunds_to_one_funder_in_one_block_conflict() {
    let f = Fixture::new(&[100], &["ann"]);
    f.fund("ann", 50);
    f.close();
    f.tally();

    let mut first = f.pending("ann", |c| {
        c.refund();
    });
    let mut second = f.pending("ann", |c| {
        c.refund();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.currency_of(&addr("ann")), HOLDING);
}

// The stake token may be the currency. The budget and the stakes are kept apart: the tally spends
// only the budget, and every voter takes back all they staked.
#[test]
fn the_stake_may_be_the_currency() {
    let people = ["alice", "bob", "funder"];
    let f = Fixture::with(Storage::Free, Stake::Currency, &[60, 60], &people);
    f.fund("funder", 100);
    f.vote("alice", ballot(&[0]), 500);
    f.vote("bob", ballot(&[1]), 500);
    f.close();
    let outcome = f.tally();
    // Each has a share of 50, short of 60.
    assert_eq!(outcome.spent, 0);
    assert_eq!(f.currency_of(&f.round), 1_100);
    assert_eq!(f.withdraw("alice"), 500);
    assert_eq!(f.withdraw("bob"), 500);
    assert_eq!(f.refund("funder"), 100);
    assert_eq!(f.currency_of(&f.round), 0);
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let vote = Vote {
        ballot: (1 << MAX_PROJECTS) - 1,
        stake: i128::MAX,
    };
    assert_eq!(encode_xdr(&vote).unwrap().len(), MAX_ITEM_BYTES as usize);
}

// With storage priced, every call that stores something pays for it: a first contribution, a
// first vote and its ballot's stake, and the stake of a ballot a vote moves to. The round pays
// only for its own items, with the native tokens its founder sent it: the budget, which the first
// contribution creates, and the outcome.
#[test]
fn callers_pay_for_what_they_store() {
    let people = ["alice", "funder"];
    let f = Fixture::with(Storage::Priced, Stake::OwnToken, &[100, 100], &people);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let (alice, funder) = (f.native(&addr("alice")), f.native(&addr("funder")));
    let paid = |who: &str, before: i128| before - f.native(&addr(who));

    let started = f.native(&f.round);
    f.fund("funder", 100);
    assert_eq!(paid("funder", funder), fee);
    let funded = f.native(&f.round);
    assert!(funded < started && started - funded <= fee);

    f.vote("alice", ballot(&[0]), 10);
    assert_eq!(paid("alice", alice), 2 * fee);
    f.vote("alice", ballot(&[0]), 10);
    assert_eq!(paid("alice", alice), 2 * fee);
    f.vote("alice", ballot(&[0, 1]), 0);
    assert_eq!(paid("alice", alice), 3 * fee);
    f.fund("funder", 100);
    assert_eq!(paid("funder", funder), fee);
    assert!(f.native(&f.round) >= funded);

    f.close();
    f.tally();
    let tallied = f.native(&f.round);
    assert!(funded - tallied <= fee);
    f.withdraw("alice");
    f.refund("funder");
    assert!(f.native(&f.round) >= tallied);
}
