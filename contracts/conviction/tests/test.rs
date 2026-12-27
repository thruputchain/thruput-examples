//! The treasury end to end, including the same-block cases.

mod common;

use common::{about, addr, call_as, start, supporter, supporter_name};
use conviction::growth::{MAX_HALF_LIVES, MAX_STAKE};
use conviction::*;
use erc20::{ERC20Client, ERC20Error};
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// What each supporter and proposer starts with, and what the treasury holds.
const BALANCE: i128 = 10_000_000;
const TREASURY: i128 = 1_000_000;

// How many supporters each test has, and what a proposal pays the treasury.
const SUPPORTERS: u32 = 64;
const FEE: i128 = 10;

const HALF_LIFE: TimeSpan = TimeSpan::from_hours(1);
const LIFETIME: TimeSpan = TimeSpan::from_hours(8);
const SECOND: TimeSpan = TimeSpan::from_secs(1);

// A request for half of the most one may ask: `β / (β − r/R)` is two, so the threshold is four
// times `m`, half the effective supply. With the fee paid, the treasury holds a little more than
// `TREASURY`, and the request a little less than half of `β`.
const HALF_THE_REACH: i128 = 250_000;

// A request for nearly the most one may ask, so that nothing passes while a test watches.
const NEARLY_THE_REACH: i128 = 499_000;

fn terms(stake_token: ContractAddress, funds_token: ContractAddress) -> Terms {
    Terms {
        stake_token: Address::new(stake_token),
        funds_token: Address::new(funds_token),
        half_life: HALF_LIFE,
        lifetime: LIFETIME,
        max_share_bps: 5_000,
        min_support_bps: 1_250,
        min_effective_supply: 100,
        proposal_fee: FEE,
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

struct Fixture {
    env: TestEnvironmentHandle,
    // Kept so that the contracts stay registered.
    code: MockContract,
    _token_code: MockContract,
    treasury: ContractAddress,
    stake_token: ContractAddress,
    funds_token: ContractAddress,
}

impl Fixture {
    // A treasury holding `TREASURY`. Supporters `0..SUPPORTERS` each hold `BALANCE` of the stake
    // token, and "proposer" and "rival" each hold `BALANCE` of the funds token, all of it on an
    // allowance to the treasury.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let creator = addr("creator");

        env.advance_block_at(start() - SECOND * 2);
        let (stake_token, funds_token) = call_as(&env, &creator, {
            let token_code = *token_code.as_hash();
            move || {
                let stake = deploy_contract(&sha256_static!("stake"), &token_code);
                let funds = deploy_contract(&sha256_static!("funds"), &token_code);
                ERC20Client::new(&stake).initialize(&creator);
                ERC20Client::new(&funds).initialize(&creator);
                for k in 0..SUPPORTERS {
                    ERC20Client::new(&stake).mint(&supporter(k), BALANCE);
                }
                for proposer in ["proposer", "rival"] {
                    ERC20Client::new(&funds).mint(&addr(proposer), BALANCE);
                }
                (stake, funds)
            }
        });
        env.advance_block_at(start());
        env.set_block_time_step(Some(SECOND));

        // The creator deploys and starts the treasury in one transaction, so nobody can start it
        // first.
        let terms = terms(stake_token, funds_token);
        let treasury = call_as(&env, &creator, {
            let code = *code.as_hash();
            move || {
                let treasury = deploy_contract(&sha256_static!("conviction"), &code);
                ConvictionClient::new(&treasury).initialize(terms);
                ERC20Client::new(&funds_token).mint(&treasury, TREASURY);
                treasury
            }
        });
        env.advance_block();
        for k in 0..SUPPORTERS {
            call_as(&env, &supporter(k), move || {
                ERC20Client::new(&stake_token).adjust_allowance(&treasury, BALANCE)
            });
        }
        for proposer in ["proposer", "rival"] {
            call_as(&env, &addr(proposer), move || {
                ERC20Client::new(&funds_token).adjust_allowance(&treasury, BALANCE)
            });
        }
        env.advance_block();

        Self {
            env,
            code,
            _token_code: token_code,
            treasury,
            stake_token,
            funds_token,
        }
    }

    // `call_as`, against the treasury.
    fn call<R: Send + 'static>(&self, caller: &str, f: impl FnOnce(ConvictionClient) -> R) -> R {
        let treasury = self.treasury;
        call_as(&self.env, &addr(caller), move || {
            f(ConvictionClient::new(&treasury))
        })
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(ConvictionClient) + 'static,
    ) -> MockTransactionHandler {
        let treasury = self.treasury;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || {
                f(ConvictionClient::new(&treasury))
            }))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: ConvictionError,
        f: impl FnOnce(ConvictionClient) -> CallError,
    ) {
        self.call(caller, move |c| {
            assert_eq!(f(c).try_as::<ConvictionError>(), Some(error));
        });
    }

    // Move to the block at `time`.
    fn at(&self, time: TimePoint) {
        self.env.advance_block_at(time);
    }

    // `proposer` proposes paying `amount` to "beneficiary", as their proposal `number`, and the
    // block ends. Returns the proposal and when it was made.
    fn propose(&self, proposer: &str, number: u32, amount: i128) -> (ProposalId, TimePoint) {
        let id = self.call(proposer, move |c| {
            c.propose(number, addr("beneficiary"), amount, about())
        });
        self.env.advance_block();
        let created = self.proposal(id).created;
        (id, created)
    }

    fn proposal(&self, id: ProposalId) -> Proposal {
        self.call("viewer", move |c| c.proposal(id)).unwrap()
    }

    // Supporter `k` stakes `amount` on `id`, and the block ends.
    fn stake(&self, k: u32, id: ProposalId, amount: i128) {
        self.call(&supporter_name(k), move |c| c.stake(id, amount));
        self.env.advance_block();
    }

    // Supporter `k` withdraws `amount` from `id`, and the block ends.
    fn withdraw(&self, k: u32, id: ProposalId, amount: i128) {
        self.call(&supporter_name(k), move |c| c.withdraw(id, amount));
        self.env.advance_block();
    }

    // "executor" executes `id`, and the block ends.
    fn execute(&self, id: ProposalId) -> i128 {
        let paid = self.call("executor", move |c| c.execute(id));
        self.env.advance_block();
        paid
    }

    fn standing(&self, id: ProposalId) -> Standing {
        self.call("viewer", move |c| c.standing(id))
    }

    fn effective_supply(&self) -> i128 {
        self.call("viewer", |c| c.effective_supply())
    }

    fn balance(&self, token: ContractAddress, who: ContractAddress) -> i128 {
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&who)
        })
    }

    fn funds(&self) -> i128 {
        self.balance(self.funds_token, self.treasury)
    }
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// How conviction passes a proposal
/////////////////////////////////////////////////////////////////////////////////////////////////

// A lone stake of 1,000 is the effective supply, so the proposal needs 500, which conviction
// reaches one half-life later, to the second.
#[test]
fn a_proposal_passes_once_its_conviction_reaches_its_threshold() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    assert_eq!(f.funds(), TREASURY + FEE);

    let staked = created + SECOND;
    f.at(staked);
    f.stake(0, id, 1_000);
    let standing = f.standing(id);
    assert_eq!(standing.status, Status::Open);
    assert_eq!(standing.stake, 1_000);
    assert_eq!(standing.threshold, Some(500));
    assert_eq!(standing.expires, created + LIFETIME);
    assert!(standing.conviction < 1);

    f.at(staked + HALF_LIFE - SECOND);
    assert_eq!(f.standing(id).conviction, 499);
    f.refused("executor", ConvictionError::NotEnoughConviction, move |c| {
        c.try_execute(id).unwrap_err()
    });

    f.at(staked + HALF_LIFE);
    assert_eq!(f.standing(id).conviction, 500);
    assert_eq!(f.execute(id), HALF_THE_REACH);
    assert_eq!(
        f.balance(f.funds_token, addr("beneficiary")),
        HALF_THE_REACH
    );
    assert_eq!(f.funds(), TREASURY + FEE - HALF_THE_REACH);
    assert_eq!(f.standing(id).status, Status::Executed);
    f.refused("executor", ConvictionError::NotOpen, move |c| {
        c.try_execute(id).unwrap_err()
    });
}

// Conviction closes half the gap to the stake every half-life, and once the stake is withdrawn,
// fades by half every half-life.
#[test]
fn withdrawing_lets_conviction_fade() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, NEARLY_THE_REACH);
    let staked = created + SECOND;
    f.at(staked);
    f.stake(0, id, 1_024);
    let at = |time: TimePoint| {
        f.at(time);
        f.standing(id).conviction
    };
    assert_eq!(at(staked + HALF_LIFE), 512);
    assert_eq!(at(staked + HALF_LIFE * 2), 768);

    f.withdraw(0, id, 1_024);
    assert_eq!(f.standing(id).stake, 0);
    assert_eq!(
        f.balance(f.stake_token, supporter(0)),
        BALANCE,
        "the stake came home"
    );
    assert_eq!(at(staked + HALF_LIFE * 3), 384);
    assert_eq!(at(staked + HALF_LIFE * 4), 192);
}

// A whale that arrives late raises the effective supply at once, and its conviction comes no
// faster than anyone's: it waits a half-life like everyone else.
#[test]
fn a_late_whale_waits_like_everyone_else() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    let staked = created + HALF_LIFE * 3;
    f.at(staked);

    f.stake(0, id, BALANCE);

    for wait in [SECOND, HALF_LIFE / 2, HALF_LIFE - SECOND] {
        f.at(staked + wait);
        let standing = f.standing(id);
        assert!(standing.conviction < standing.threshold.unwrap());
        f.refused("executor", ConvictionError::NotEnoughConviction, move |c| {
            c.try_execute(id).unwrap_err()
        });
    }
    f.at(staked + HALF_LIFE);
    assert_eq!(f.execute(id), HALF_THE_REACH);
}

// A stake in the block a proposal passes in changes neither its conviction nor the effective
// supply it is judged on, so both land, in either order.
#[test]
fn a_stake_and_an_execution_in_one_block_both_land() {
    for stake_first in [true, false] {
        let f = Fixture::new();
        let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
        f.at(created + SECOND);
        f.stake(0, id, 1_000);
        f.at(created + SECOND + HALF_LIFE);

        let mut late = f.pending(&supporter_name(1), move |c| c.stake(id, BALANCE));
        let mut execute = f.pending("executor", move |c| {
            assert_eq!(c.execute(id), HALF_THE_REACH);
        });
        let (first, second) = if stake_first {
            (&mut late, &mut execute)
        } else {
            (&mut execute, &mut late)
        };
        assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
        assert_eq!(second.try_commit_transaction(), TryCommitResult::Ok);
        drop((late, execute));
        f.env.advance_block();

        assert_eq!(f.standing(id).status, Status::Executed);
        assert_eq!(f.standing(id).stake, 1_000 + BALANCE);
        assert_eq!(
            f.balance(f.funds_token, addr("beneficiary")),
            HALF_THE_REACH
        );
    }
}

// Asking for half of the treasury, the most one may, or more, needs more than any stake has.
#[test]
fn asking_for_too_much_never_passes() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, TREASURY / 2 + FEE / 2);
    f.at(created + SECOND);
    f.stake(0, id, BALANCE);
    f.at(created + HALF_LIFE * 7);
    let standing = f.standing(id);
    assert_eq!(standing.threshold, None);
    assert!(standing.conviction > BALANCE * 99 / 100);
    f.refused("executor", ConvictionError::Unreachable, move |c| {
        c.try_execute(id).unwrap_err()
    });
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// A crowd at once
/////////////////////////////////////////////////////////////////////////////////////////////////

// Every supporter stakes on one proposal in one block, and none conflicts. Together they build
// what one supporter staking as much would.
#[test]
fn a_crowd_stakes_in_one_block() {
    let crowd = Fixture::new();
    let alone = Fixture::new();
    let crowd_stake = 10 * i128::from(SUPPORTERS);
    let (id, created) = crowd.propose("proposer", 0, HALF_THE_REACH);
    let (lone_id, lone_created) = alone.propose("proposer", 0, HALF_THE_REACH);
    assert_eq!(created, lone_created);

    crowd.at(created + SECOND);
    let mut stakes: Vec<_> = (0..SUPPORTERS)
        .map(|k| crowd.pending(&supporter_name(k), move |c| c.stake(id, 10)))
        .collect();
    for tx in &mut stakes {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(stakes);
    crowd.env.advance_block();
    alone.at(created + SECOND);
    alone.stake(0, lone_id, crowd_stake);

    for wait in [HALF_LIFE / 3, HALF_LIFE, HALF_LIFE * 5] {
        crowd.at(created + SECOND + wait);
        alone.at(created + SECOND + wait);
        assert_eq!(crowd.standing(id), alone.standing(lone_id));
    }
    assert_eq!(crowd.standing(id).stake, crowd_stake);
    assert_eq!(crowd.effective_supply(), crowd_stake);
}

// Stakes and withdrawals in one block add up the same in any order.
#[test]
fn stakes_and_withdrawals_merge_in_any_order() {
    let standings: Vec<Standing> = [false, true]
        .into_iter()
        .map(|reverse| {
            let f = Fixture::new();
            let (id, created) = f.propose("proposer", 0, NEARLY_THE_REACH);
            f.at(created + SECOND);
            f.stake(0, id, 1_000);
            f.stake(1, id, 400);
            f.at(created + HALF_LIFE);

            let mut block = vec![
                f.pending(&supporter_name(0), move |c| c.withdraw(id, 300)),
                f.pending(&supporter_name(1), move |c| c.withdraw(id, 400)),
                f.pending(&supporter_name(2), move |c| c.stake(id, 500)),
                f.pending(&supporter_name(3), move |c| c.stake(id, 700)),
            ];
            if reverse {
                block.reverse();
            }
            for tx in &mut block {
                assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
            }
            drop(block);
            f.at(created + HALF_LIFE * 3);
            f.standing(id)
        })
        .collect();
    assert_eq!(standings[0], standings[1]);
    assert_eq!(standings[0].stake, 1_000 - 300 + 500 + 700);
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Locks and limits
/////////////////////////////////////////////////////////////////////////////////////////////////

// Two proposals that each pass alone, executed in one block: the block pays one. In the next, the
// other is judged on the smaller treasury, and needs more than its stake can ever give.
#[test]
fn a_block_pays_one_proposal() {
    let f = Fixture::new();
    let request = 200_000;
    let (first, created) = f.propose("proposer", 0, request);
    let (second, _) = f.propose("rival", 0, request);
    f.at(created + SECOND * 2);
    f.call(&supporter_name(0), move |c| c.stake(first, 1_000));
    f.call(&supporter_name(1), move |c| c.stake(second, 1_000));

    // Each needs `m · S · (0.5 / 0.3)²`, about 0.7 of its stake, and has 0.75.
    f.at(created + SECOND * 2 + HALF_LIFE * 2);
    for id in [first, second] {
        let standing = f.standing(id);
        assert_eq!(standing.conviction, 750);
        assert!(standing.threshold.unwrap() < 700);
    }

    let mut one = f.pending("executor", move |c| {
        c.execute(first);
    });
    let mut other = f.pending("executor", move |c| {
        c.execute(second);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(other.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((one, other));
    f.env.advance_block();

    // Now `r / R` is a quarter, so the threshold is four times `m · S`: all of its stake.
    let standing = f.standing(second);
    assert_eq!(standing.threshold, Some(1_000));
    f.refused("executor", ConvictionError::NotEnoughConviction, move |c| {
        c.try_execute(second).unwrap_err()
    });
    assert_eq!(f.funds(), TREASURY + 2 * FEE - request);
}

// A transaction that executes two proposals is refused the second: a block pays one, whoever
// calls.
#[test]
fn one_transaction_pays_one_proposal() {
    let f = Fixture::new();
    let (first, created) = f.propose("proposer", 0, 1_000);
    let (second, _) = f.propose("rival", 0, 1_000);
    f.at(created + SECOND * 2);
    f.call(&supporter_name(0), move |c| c.stake(first, 1_000));
    f.call(&supporter_name(1), move |c| c.stake(second, 1_000));
    f.at(created + SECOND * 2 + HALF_LIFE * 2);

    let refusal = f.call("executor", move |c| {
        c.execute(first);
        c.try_execute(second)
            .unwrap_err()
            .try_as::<ConvictionError>()
    });
    assert_eq!(refusal, Some(ConvictionError::PaidThisBlock));
    f.env.advance_block();
    assert_eq!(f.execute(second), 1_000);
}

// A proposal executed twice in one block is paid once.
#[test]
fn a_proposal_is_paid_once() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    f.at(created + SECOND);
    f.stake(0, id, 1_000);
    f.at(created + SECOND + HALF_LIFE);
    let mut one = f.pending("executor", move |c| {
        c.execute(id);
    });
    let mut again = f.pending("beneficiary", move |c| {
        c.execute(id);
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(again.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((one, again));
    f.env.advance_block();
    assert_eq!(
        f.balance(f.funds_token, addr("beneficiary")),
        HALF_THE_REACH
    );
}

// An execution and a cancellation of one proposal in one block: one lands.
#[test]
fn an_execution_and_a_cancellation_conflict() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    f.at(created + SECOND);
    f.stake(0, id, 1_000);
    f.at(created + SECOND + HALF_LIFE);
    let mut execute = f.pending("executor", move |c| {
        c.execute(id);
    });
    let mut cancel = f.pending("proposer", move |c| c.cancel(id));
    assert_eq!(execute.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(cancel.try_commit_transaction()).contains(&DbConflictCode::ValueMismatch));
    drop((execute, cancel));
    f.env.advance_block();
    assert_eq!(f.standing(id).status, Status::Executed);
}

// A proposal holds at most `MAX_STAKE`, and two stakes racing for the last of its room in one
// block: one lands.
#[test]
fn the_room_on_a_proposal_goes_to_one_stake() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, NEARLY_THE_REACH);
    let (stake_token, treasury) = (f.stake_token, f.treasury);
    call_as(&f.env, &addr("creator"), move || {
        ERC20Client::new(&stake_token).mint(&supporter(0), MAX_STAKE)
    });
    f.call(&supporter_name(0), move |_| {
        ERC20Client::new(&stake_token).adjust_allowance(&treasury, MAX_STAKE)
    });
    f.at(created + SECOND);
    f.stake(0, id, MAX_STAKE - 10);

    f.refused(
        &supporter_name(1),
        ConvictionError::ProposalFull,
        move |c| c.try_stake(id, 11).unwrap_err(),
    );
    let mut racers: Vec<_> = (1..3)
        .map(|k| f.pending(&supporter_name(k), move |c| c.stake(id, 6)))
        .collect();
    assert_eq!(racers[0].try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(racers[1].try_commit_transaction()).contains(&DbConflictCode::BoundsExceeded)
    );
    drop(racers);
    f.env.advance_block();
    assert_eq!(f.standing(id).stake, MAX_STAKE - 4);
    assert_eq!(f.balance(f.stake_token, supporter(2)), BALANCE);

    // To the end of its lifetime with the largest stake, and the sums hold.
    f.at(created + LIFETIME - SECOND);
    assert!(f.standing(id).conviction > MAX_STAKE / 2);
}

// A supporter withdraws at most what they staked, and two withdrawals in one block that add up
// to more: one lands.
#[test]
fn withdrawals_take_out_what_was_put_in() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, NEARLY_THE_REACH);
    f.at(created + SECOND);
    f.stake(0, id, 1_000);
    f.refused(&supporter_name(0), ConvictionError::BadAmount, move |c| {
        c.try_withdraw(id, 0).unwrap_err()
    });
    f.refused(
        &supporter_name(0),
        ConvictionError::NotEnoughStaked,
        move |c| c.try_withdraw(id, 1_001).unwrap_err(),
    );
    let mut one = f.pending(&supporter_name(0), move |c| c.withdraw(id, 600));
    let mut two = f.pending(&supporter_name(0), move |c| c.withdraw(id, 600));
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::BoundsExceeded));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.call("viewer", move |c| c.stake_of(id, supporter(0))), 400);
    assert_eq!(f.balance(f.stake_token, supporter(0)), BALANCE - 400);
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Closing, and getting stakes back
/////////////////////////////////////////////////////////////////////////////////////////////////

// A stake left on a closed proposal still counts in the effective supply, and raises every
// threshold, until anyone releases it to its supporter.
#[test]
fn a_stake_left_on_a_closed_proposal_counts_until_released() {
    let f = Fixture::new();
    let (paid, created) = f.propose("proposer", 0, HALF_THE_REACH);
    let (next, _) = f.propose("proposer", 1, 100_000);
    f.at(created + SECOND * 2);
    f.stake(0, paid, 1_000);
    f.stake(1, next, 200);
    f.at(created + SECOND * 2 + HALF_LIFE * 2);
    f.execute(paid);

    assert_eq!(f.effective_supply(), 1_200);
    let before = f.standing(next).threshold.unwrap();
    f.refused("keeper", ConvictionError::StillOpen, move |c| {
        c.try_release(next, supporter(1)).unwrap_err()
    });
    assert_eq!(
        f.call("keeper", move |c| c.release(paid, supporter(0))),
        1_000
    );
    f.env.advance_block();
    assert_eq!(f.effective_supply(), 200);
    assert!(f.standing(next).threshold.unwrap() < before / 5);
    assert_eq!(f.balance(f.stake_token, supporter(0)), BALANCE);
    f.refused("keeper", ConvictionError::NotEnoughStaked, move |c| {
        c.try_release(paid, supporter(0)).unwrap_err()
    });
}

// Two releases of one stake in one block: it comes home once.
#[test]
fn a_stake_is_released_once() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    f.at(created + SECOND);
    f.stake(0, id, 1_000);
    f.call("proposer", move |c| c.cancel(id));
    f.env.advance_block();

    let mut one = f.pending("keeper", move |c| {
        c.release(id, supporter(0));
    });
    let mut two = f.pending(&supporter_name(0), move |c| {
        c.release(id, supporter(0));
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::BoundsExceeded));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.balance(f.stake_token, supporter(0)), BALANCE);
    assert_eq!(f.balance(f.stake_token, f.treasury), 0);
}

// Once its lifetime runs out, a proposal takes no stakes and pays nothing, and its stakes go home.
#[test]
fn an_expired_proposal_returns_its_stakes() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    f.at(created + SECOND);
    f.stake(0, id, 1_000);
    f.stake(1, id, 500);
    f.at(created + LIFETIME);

    let standing = f.standing(id);
    assert_eq!(standing.status, Status::Expired);
    f.refused("executor", ConvictionError::NotOpen, move |c| {
        c.try_execute(id).unwrap_err()
    });
    f.refused(&supporter_name(2), ConvictionError::NotOpen, move |c| {
        c.try_stake(id, 1).unwrap_err()
    });
    f.call("keeper", move |c| c.release(id, supporter(0)));
    f.call(&supporter_name(1), move |c| c.withdraw(id, 500));
    f.env.advance_block();
    assert_eq!(f.balance(f.stake_token, supporter(0)), BALANCE);
    assert_eq!(f.balance(f.stake_token, supporter(1)), BALANCE);
    assert_eq!(f.effective_supply(), 100);
    // The conviction it expired with stays as it was.
    f.at(created + HALF_LIFE * 9);
    let after = f.standing(id);
    assert_eq!((after.stake, after.conviction), (0, standing.conviction));
}

// Only the proposer cancels, while the proposal is open; then it takes no stakes and pays
// nothing.
#[test]
fn a_proposer_cancels_their_own_proposal() {
    let f = Fixture::new();
    let (id, created) = f.propose("proposer", 0, HALF_THE_REACH);
    f.at(created + SECOND);
    f.stake(0, id, 1_000);
    f.refused("rival", ConvictionError::NotProposer, move |c| {
        c.try_cancel(id).unwrap_err()
    });
    f.call("proposer", move |c| c.cancel(id));
    f.at(created + HALF_LIFE * 2);
    assert_eq!(f.standing(id).status, Status::Cancelled);
    f.refused("executor", ConvictionError::NotOpen, move |c| {
        c.try_execute(id).unwrap_err()
    });
    f.refused(&supporter_name(1), ConvictionError::NotOpen, move |c| {
        c.try_stake(id, 1).unwrap_err()
    });
    f.refused("proposer", ConvictionError::NotOpen, move |c| {
        c.try_cancel(id).unwrap_err()
    });
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Proposals and terms
/////////////////////////////////////////////////////////////////////////////////////////////////

// Each proposer numbers their own proposals; a number is used once, and a proposal sent twice in
// one block lands once and pays its fee once.
#[test]
fn proposers_number_their_own_proposals() {
    let f = Fixture::new();
    f.propose("proposer", 7, 1_000);
    let (rival, _) = f.propose("rival", 7, 1_000);
    f.refused("proposer", ConvictionError::ProposalTaken, move |c| {
        c.try_propose(7, addr("beneficiary"), 1, about())
            .unwrap_err()
    });
    f.refused("proposer", ConvictionError::BadAmount, move |c| {
        c.try_propose(8, addr("beneficiary"), 0, about())
            .unwrap_err()
    });

    let send = |c: ConvictionClient| {
        c.propose(9, addr("beneficiary"), 1_000, about());
    };
    let mut one = f.pending("proposer", send);
    let mut again = f.pending("proposer", send);
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(again.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((one, again));
    f.env.advance_block();
    assert_eq!(f.funds(), TREASURY + 3 * FEE);
    assert_eq!(
        f.balance(f.funds_token, addr("proposer")),
        BALANCE - 2 * FEE
    );
    assert_eq!(f.proposal(rival).amount, 1_000);
}

// A proposer pays the fee, on an allowance, or cannot propose.
#[test]
fn a_proposal_pays_its_fee() {
    let f = Fixture::new();
    let error = f.call("stranger", |c| {
        c.try_propose(0, addr("beneficiary"), 1_000, about())
            .unwrap_err()
            .try_as::<ERC20Error>()
    });
    assert_eq!(error, Some(ERC20Error::TooLarge));
}

#[test]
fn the_terms_are_checked() {
    let f = Fixture::new();
    let (stake_token, funds_token) = (f.stake_token, f.funds_token);
    let changes: [fn(&mut Terms); 13] = [
        |t| t.stake_token = Address::new(ContractAddress::default()),
        |t| t.funds_token = t.stake_token,
        |t| t.half_life = MIN_HALF_LIFE - SECOND,
        |t| t.half_life = MAX_HALF_LIFE + SECOND,
        |t| t.lifetime = TimeSpan::ZERO,
        |t| t.lifetime = t.half_life * u64::from(MAX_HALF_LIVES) + SECOND,
        |t| t.max_share_bps = 0,
        |t| t.max_share_bps = 10_001,
        |t| t.min_support_bps = 0,
        |t| t.min_support_bps = 10_001,
        |t| t.min_effective_supply = 0,
        |t| t.min_effective_supply = MAX_STAKE + 1,
        |t| t.proposal_fee = -1,
    ];
    let code = *f.code.as_hash();
    for (n, change) in changes.iter().enumerate() {
        let mut bad_terms = terms(stake_token, funds_token);
        change(&mut bad_terms);
        let salt = u8::try_from(n).unwrap();
        let error = f.call("creator", move |_| {
            let fresh = deploy_contract(&SHA256Hash::from([salt; 32]), &code);
            ConvictionClient::new(&fresh)
                .try_initialize(bad_terms)
                .unwrap_err()
        });
        assert_eq!(
            error.try_as::<ConvictionError>(),
            Some(ConvictionError::InvalidTerms),
            "terms {n}"
        );
    }
    let good = terms(stake_token, funds_token);
    f.refused("creator", ConvictionError::AlreadyInitialized, move |c| {
        c.try_initialize(good).unwrap_err()
    });
    assert_eq!(
        f.call("viewer", |c| c.terms()),
        terms(stake_token, funds_token)
    );
}
