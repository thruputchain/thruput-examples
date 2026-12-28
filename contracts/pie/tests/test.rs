//! The pot end to end, including the same-block cases.

mod common;

use common::{
    Rng, Wish, addr, call_as, fractions, giver, giver_name, solve, split_of, start, to_index,
};
use erc20::ERC20Client;
use pie::split::{MAX_RECIPIENTS, MIN_RECIPIENTS, Split};
use pie::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// What each giver starts with, all of it on an allowance to the pot.
const BALANCE: i128 = 1_000_000;

// How many numbered givers each test has, besides Ana, Ben and Cy.
const GIVERS: u32 = 64;

const SECOND: TimeSpan = TimeSpan::from_secs(1);
const OPEN_FOR: TimeSpan = TimeSpan::from_days(7);

const CIRCLE: [&str; 3] = ["food-bank", "library", "park"];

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

fn amounts(paid: &[i128]) -> Amounts {
    Amounts::from_slice(paid).unwrap()
}

struct Fixture {
    env: TestEnvironmentHandle,
    // Kept so that the contracts stay registered.
    code: MockContract,
    _token_code: MockContract,
    pie: ContractAddress,
    token: ContractAddress,
    recipients: Vec<ContractAddress>,
    closes: TimePoint,
}

impl Fixture {
    // A pot split among `names`, open for `OPEN_FOR`, taking gifts of at least `min_gift`. Ana,
    // Ben, Cy and givers `0..GIVERS` each hold `BALANCE` of the token, all of it on an allowance
    // to the pot.
    fn with_min_gift(names: &[&str], min_gift: i128) -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let creator = addr("creator");
        let givers: Vec<ContractAddress> = ["ana", "ben", "cy"]
            .iter()
            .map(|name| addr(name))
            .chain((0..GIVERS).map(giver))
            .collect();

        env.advance_block_at(start() - SECOND * 2);
        let token = call_as(&env, &creator, {
            let token_code = *token_code.as_hash();
            let givers = givers.clone();
            move || {
                let token = deploy_contract(&sha256_static!("token"), &token_code);
                ERC20Client::new(&token).initialize(&creator);
                for giver in &givers {
                    ERC20Client::new(&token).mint(giver, BALANCE);
                }
                token
            }
        });
        env.advance_block_at(start());
        env.set_block_time_step(Some(SECOND));

        // The creator deploys and starts the pot in one transaction, so nobody can start it first.
        let recipients: Vec<ContractAddress> = names.iter().map(|name| addr(name)).collect();
        let closes = start() + OPEN_FOR;
        let terms = Terms {
            token: Address::new(token),
            recipients: Recipients::from_slice(&recipients).unwrap(),
            closes,
            min_gift,
        };
        let pie = call_as(&env, &creator, {
            let code = *code.as_hash();
            move || {
                let pie = deploy_contract(&sha256_static!("pie"), &code);
                PieClient::new(&pie).initialize(terms);
                pie
            }
        });
        env.advance_block();
        for giver in givers {
            call_as(&env, &giver, move || {
                ERC20Client::new(&token).adjust_allowance(&pie, BALANCE)
            });
        }
        env.advance_block();

        Self {
            env,
            code,
            _token_code: token_code,
            pie,
            token,
            recipients,
            closes,
        }
    }

    fn new(names: &[&str]) -> Self {
        Self::with_min_gift(names, 1)
    }

    // `call_as`, against the pot.
    fn call<R: Send + 'static>(&self, caller: &str, f: impl FnOnce(PieClient) -> R) -> R {
        let pie = self.pie;
        call_as(&self.env, &addr(caller), move || f(PieClient::new(&pie)))
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(&self, caller: &str, f: impl FnOnce(PieClient) + 'static) -> MockTransactionHandler {
        let pie = self.pie;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(PieClient::new(&pie))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: PieError, f: impl FnOnce(PieClient) -> CallError) {
        self.call(caller, move |c| {
            assert_eq!(f(c).try_as::<PieError>(), Some(error));
        });
    }

    // `giver` gives `amount` and backs `percents`, and the block ends.
    fn give(&self, giver: &str, amount: i128, percents: &[u32]) {
        let percents = split_of(percents);
        self.call(giver, move |c| c.give(amount, percents));
        self.env.advance_block();
    }

    // `giver` backs `percents` instead, and the block ends.
    fn resplit(&self, giver: &str, percents: &[u32]) {
        let percents = split_of(percents);
        self.call(giver, move |c| c.resplit(percents));
        self.env.advance_block();
    }

    // Move to the block where giving closes.
    fn close(&self) {
        self.env.advance_block_at(self.closes);
    }

    // "settler" settles the pot, and the block ends.
    fn settle(&self) -> Settlement {
        let settlement = self.call("settler", |c| c.settle());
        self.env.advance_block();
        settlement
    }

    fn quote(&self) -> Settlement {
        self.call("viewer", |c| c.quote())
    }

    fn gift_of(&self, giver: &str) -> Option<Gift> {
        let giver = addr(giver);
        self.call("viewer", move |c| c.gift_of(giver))
    }

    fn balance(&self, who: ContractAddress) -> i128 {
        let token = self.token;
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&who)
        })
    }

    fn received(&self) -> Vec<i128> {
        self.recipients.iter().map(|&r| self.balance(r)).collect()
    }

    // The README's giving circle, given.
    fn circle() -> Self {
        let f = Self::new(&CIRCLE);
        f.give("ana", 400, &[30, 20, 50]);
        f.give("ben", 200, &[50, 0, 50]);
        f.give("cy", 600, &[0, 30, 70]);
        f
    }
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// How the pot is split
/////////////////////////////////////////////////////////////////////////////////////////////////

// The giving circle in the README: Ana gives 400 for 30/20/50, Ben 200 for 50/0/50, and Cy 600 for
// 0/30/70. The pot of 1,200 is paid out 25/25/50.
#[test]
fn the_circle_in_the_readme() {
    let f = Fixture::new(&CIRCLE);
    f.give("ana", 400, &[30, 20, 50]);
    f.give("ben", 200, &[50, 0, 50]);
    f.give("cy", 600, &[0, 30, 70]);
    assert_eq!(
        f.gift_of("ana"),
        Some(Gift {
            amount: 400,
            split: split_of(&[30, 20, 50]),
        })
    );
    assert_eq!(f.call("viewer", |c| c.pot()), 1_200);
    let expected = Settlement {
        pot: 1_200,
        paid: amounts(&[300, 300, 600]),
    };
    assert_eq!(f.quote(), expected);

    f.close();
    assert_eq!(f.settle(), expected);
    assert_eq!(f.received(), [300, 300, 600]);
    assert_eq!(f.balance(f.pie), 0);
    assert_eq!(f.call("viewer", |c| c.settlement()), Some(expected));
}

// Ana wants 30/20/50. Saying 65/15/20 would pay her under the mean of the splits, but here it
// moves the pot to 30/30/40, twice as far from what she wants.
#[test]
fn overstating_moves_the_pot_away() {
    let f = Fixture::circle();
    f.resplit("ana", &[65, 15, 20]);
    assert_eq!(f.quote().paid, amounts(&[360, 360, 480]));
}

// Each giver backs one recipient, and each recipient is paid exactly what was given for it.
#[test]
fn one_cause_each_gets_what_was_given_for_it() {
    let f = Fixture::new(&CIRCLE);
    f.give("ana", 700, &[100, 0, 0]);
    f.give("ben", 200, &[0, 100, 0]);
    f.give("cy", 100, &[0, 100, 0]);
    assert_eq!(f.quote().paid, amounts(&[700, 300, 0]));
}

// Cy's 600, given from three accounts of 200 for the same split, weighs what it did from one.
#[test]
fn splitting_a_gift_among_accounts_changes_nothing() {
    let f = Fixture::new(&CIRCLE);
    f.give("ana", 400, &[30, 20, 50]);
    f.give("ben", 200, &[50, 0, 50]);
    for k in 0..3 {
        f.give(&giver_name(k), 200, &[0, 30, 70]);
    }
    assert_eq!(f.quote(), Fixture::circle().quote());
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// A crowd gives at once
/////////////////////////////////////////////////////////////////////////////////////////////////

// What a giver in the crowd gives, the split they back first, and the one they back instead.
#[derive(Clone)]
struct Plan {
    amount: i128,
    split: Split,
    new_split: Split,
}

fn crowd(recipients: usize) -> Vec<Plan> {
    let mut rng = Rng(0x5eed_1001);
    (0..GIVERS)
        .map(|_| Plan {
            amount: i128::from(rng.between(1, 100_000)),
            split: rng.split(recipients),
            new_split: rng.split(recipients),
        })
        .collect()
}

// Half the crowd gives; then those givers resplit while the other half gives, in one block.
// Committed in either order, the block leaves the pot as one transaction a block would.
#[test]
fn a_crowd_gives_and_resplits_in_one_block_in_any_order() {
    let names: Vec<String> = (0..MAX_RECIPIENTS).map(|k| format!("cause-{k}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let crowd = crowd(names.len());
    let half = GIVERS / 2;
    let first: Vec<u32> = (0..half).collect();
    let second: Vec<u32> = (half..GIVERS).collect();
    let gift = |f: &Fixture, k: u32| {
        let plan = crowd[to_index(k)].clone();
        f.pending(&giver_name(k), move |c| c.give(plan.amount, plan.split))
    };
    let resplit = |f: &Fixture, k: u32| {
        let plan = crowd[to_index(k)].clone();
        f.pending(&giver_name(k), move |c| c.resplit(plan.new_split))
    };

    // One at a time, a block each.
    let one_by_one = Fixture::new(&names);
    let commit_alone = |mut tx: MockTransactionHandler| {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        drop(tx);
        one_by_one.env.advance_block();
    };
    for &k in &first {
        commit_alone(gift(&one_by_one, k));
    }
    for (&k, &other) in first.iter().zip(&second) {
        commit_alone(resplit(&one_by_one, k));
        commit_alone(gift(&one_by_one, other));
    }
    let expected = one_by_one.quote();
    assert_eq!(
        expected.pot,
        crowd.iter().map(|plan| plan.amount).sum::<i128>()
    );

    for reversed in [false, true] {
        let f = Fixture::new(&names);
        let mut block: Vec<_> = first.iter().map(|&k| gift(&f, k)).collect();
        for tx in &mut block {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(block);
        f.env.advance_block();

        let mut block: Vec<_> = first
            .iter()
            .map(|&k| resplit(&f, k))
            .chain(second.iter().map(|&k| gift(&f, k)))
            .collect();
        if reversed {
            block.reverse();
        }
        for tx in &mut block {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(block);
        f.env.advance_block();
        assert_eq!(f.quote(), expected);

        f.close();
        assert_eq!(f.settle(), expected);
        assert_eq!(f.received(), expected.paid.as_slice());
        assert_eq!(f.balance(f.pie), 0);
    }
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Giving again, and changing your mind
/////////////////////////////////////////////////////////////////////////////////////////////////

// A second gift backs a new split with everything given: the pot is as if Ana had given it all
// for the new split.
#[test]
fn giving_again_moves_everything_given() {
    let f = Fixture::circle();
    f.give("ana", 200, &[0, 0, 100]);
    assert_eq!(
        f.gift_of("ana"),
        Some(Gift {
            amount: 600,
            split: split_of(&[0, 0, 100]),
        })
    );

    let fresh = Fixture::new(&CIRCLE);
    fresh.give("ana", 600, &[0, 0, 100]);
    fresh.give("ben", 200, &[50, 0, 50]);
    fresh.give("cy", 600, &[0, 30, 70]);
    assert_eq!(f.quote(), fresh.quote());
}

// A resplit moves a giver's weight and gives nothing more.
#[test]
fn a_resplit_moves_the_weight() {
    let f = Fixture::circle();
    f.resplit("ana", &[0, 0, 100]);

    let fresh = Fixture::new(&CIRCLE);
    fresh.give("ana", 400, &[0, 0, 100]);
    fresh.give("ben", 200, &[50, 0, 50]);
    fresh.give("cy", 600, &[0, 30, 70]);
    assert_eq!(f.quote(), fresh.quote());
    assert_eq!(f.balance(f.pie), 1_200);

    f.refused("dee", PieError::NoGift, |c| {
        c.try_resplit(split_of(&[100, 0, 0])).unwrap_err()
    });
}

// Two gifts from one giver in one block would each take the gift before them out of the counts.
// The second fails at commit, whether or not the two are alike.
#[test]
fn a_giver_gives_once_a_block() {
    for second in [[30, 20, 50], [100, 0, 0]] {
        let f = Fixture::new(&CIRCLE);
        f.give("ana", 400, &[30, 20, 50]);
        let mut one = f.pending("ana", |c| c.give(100, split_of(&[30, 20, 50])));
        let mut two = f.pending("ana", move |c| c.give(100, split_of(&second)));
        assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
        assert!(
            conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
        );
        drop((one, two));
        f.env.advance_block();
        assert_eq!(f.gift_of("ana").unwrap().amount, 500);
        assert_eq!(f.quote().paid, amounts(&[150, 100, 250]));
    }
}

// Within one transaction, a second gift sees the first, so the two add up.
#[test]
fn two_gifts_in_one_transaction() {
    let f = Fixture::new(&CIRCLE);
    f.call("ana", |c| {
        c.give(100, split_of(&[100, 0, 0]));
        c.give(100, split_of(&[0, 100, 0]));
    });
    f.env.advance_block();
    assert_eq!(
        f.gift_of("ana"),
        Some(Gift {
            amount: 200,
            split: split_of(&[0, 100, 0]),
        })
    );
    assert_eq!(f.quote().paid, amounts(&[0, 200, 0]));
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// Closing and settling
/////////////////////////////////////////////////////////////////////////////////////////////////

// Giving is open until the close, to the second, and settling from it.
#[test]
fn settling_opens_as_giving_closes() {
    let f = Fixture::circle();
    f.env.advance_block_at(f.closes - SECOND);
    f.refused("settler", PieError::StillOpen, |c| {
        c.try_settle().unwrap_err()
    });
    f.give("ana", 100, &[30, 20, 50]);

    f.close();
    f.refused("ana", PieError::Closed, |c| {
        c.try_give(100, split_of(&[30, 20, 50])).unwrap_err()
    });
    f.refused("ana", PieError::Closed, |c| {
        c.try_resplit(split_of(&[100, 0, 0])).unwrap_err()
    });
    assert_eq!(f.settle().pot, 1_300);
}

// Two settlements in one block would each find the pot unpaid. The second fails at commit, and a
// later one is refused.
#[test]
fn a_pot_is_settled_once() {
    let f = Fixture::circle();
    f.close();
    let mut one = f.pending("settler", |c| {
        c.settle();
    });
    let mut two = f.pending("recipient", |c| {
        c.settle();
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();
    f.refused("settler", PieError::AlreadySettled, |c| {
        c.try_settle().unwrap_err()
    });
    assert_eq!(f.received(), [300, 300, 600]);
}

#[test]
fn one_transaction_settles_once() {
    let f = Fixture::circle();
    f.close();
    f.call("settler", |c| {
        c.settle();
        assert_eq!(
            c.try_settle().unwrap_err().try_as::<PieError>(),
            Some(PieError::AlreadySettled)
        );
    });
    f.env.advance_block();
    assert_eq!(f.received(), [300, 300, 600]);
}

// With the circle's gifts at 2, 1 and 3, the shares are 1.5, 1.5 and 3 tokens. Each is rounded
// down, and the token left over goes to the food bank, the first of the two rounding shorted most.
#[test]
fn the_payments_add_up_to_the_pot() {
    let f = Fixture::new(&CIRCLE);
    f.give("ana", 2, &[30, 20, 50]);
    f.give("ben", 1, &[50, 0, 50]);
    f.give("cy", 3, &[0, 30, 70]);
    f.close();
    assert_eq!(f.settle().paid, amounts(&[2, 1, 3]));
    assert_eq!(f.balance(f.pie), 0);
}

// Payments are whole units, each within a unit of its exact share, so a lie can come out nearer
// the giver's ideal by under two units a recipient, and no more. One token for 0/50/50 goes to the
// library, as 0/100/0 would send it.
#[test]
fn rounding_is_all_a_lie_can_win() {
    let f = Fixture::new(&CIRCLE);
    f.give("ana", 1, &[0, 50, 50]);
    assert_eq!(f.quote().paid, amounts(&[0, 1, 0]));

    let mut rng = Rng(0x5eed_1002);
    for _ in 0..12 {
        let recipients = rng.count_between(MIN_RECIPIENTS, CIRCLE.len());
        let givers = rng.count_between(1, 3);
        let f = Fixture::new(&CIRCLE[..recipients]);
        let gifts: Vec<Wish> = ["ana", "ben", "cy"][..givers]
            .iter()
            .map(|name| {
                let gift = (u128::from(rng.between(1, 12)), rng.split(recipients));
                f.give(name, i128::try_from(gift.0).unwrap(), &gift.1);
                gift
            })
            .collect();
        let pot: u128 = gifts.iter().map(|g| g.0).sum();
        let honest: Vec<u128> = f.quote().paid.iter().map(|&p| p.unsigned_abs()).collect();

        let (nums, den) = fractions(&solve(recipients, &gifts));
        for (&paid, &num) in honest.iter().zip(&nums) {
            assert!((100 * den * paid).abs_diff(pot * num) < 100 * den);
        }
        // How far payments are from Ana's ideal, in hundredths of a unit.
        let ideal = gifts[0].1.clone();
        let off = |paid: &[u128]| -> u128 {
            paid.iter()
                .zip(&ideal)
                .map(|(&p, &want)| (100 * p).abs_diff(pot * u128::from(want)))
                .sum()
        };
        for _ in 0..10 {
            f.resplit("ana", &rng.split(recipients));
            let lied: Vec<u128> = f.quote().paid.iter().map(|&p| p.unsigned_abs()).collect();
            assert!(off(&lied) + 200 * u128::try_from(recipients).unwrap() > off(&honest));
        }
    }
}

#[test]
fn an_empty_pot_settles_to_nothing() {
    let f = Fixture::new(&CIRCLE);
    f.close();
    assert_eq!(
        f.settle(),
        Settlement {
            pot: 0,
            paid: amounts(&[0, 0, 0]),
        }
    );
}

// Tokens sent to the pot without `give` back no split, so they are not paid out: otherwise a
// recipient could give a little to steer a lot.
#[test]
fn tokens_sent_directly_carry_no_weight() {
    let f = Fixture::circle();
    let (token, pie) = (f.token, f.pie);
    call_as(&f.env, &addr("ana"), move || {
        ERC20Client::new(&token).transfer(&pie, 1_000)
    });
    f.env.advance_block();
    assert_eq!(f.quote().pot, 1_200);
    f.close();
    assert_eq!(f.settle().paid, amounts(&[300, 300, 600]));
    assert_eq!(f.balance(f.pie), 1_000);
}

/////////////////////////////////////////////////////////////////////////////////////////////////
// What the pot refuses
/////////////////////////////////////////////////////////////////////////////////////////////////

#[test]
fn splits_and_gifts_are_checked() {
    let f = Fixture::with_min_gift(&CIRCLE, 10);
    for percents in [
        &[50, 50][..],
        &[30, 20, 49],
        &[30, 20, 51],
        &[30, 20, 50, 0],
    ] {
        let percents = split_of(percents);
        f.refused("ana", PieError::InvalidSplit, move |c| {
            c.try_give(10, percents).unwrap_err()
        });
    }
    for amount in [-1, 0, 9] {
        f.refused("ana", PieError::GiftTooSmall, move |c| {
            c.try_give(amount, split_of(&[30, 20, 50])).unwrap_err()
        });
    }
    f.give("ana", 10, &[30, 20, 50]);
    f.refused("ana", PieError::InvalidSplit, |c| {
        c.try_resplit(split_of(&[30, 20])).unwrap_err()
    });
}

#[test]
fn the_terms_are_checked() {
    let f = Fixture::new(&CIRCLE);
    let good = Terms {
        token: Address::new(f.token),
        recipients: Recipients::from_slice(&f.recipients).unwrap(),
        closes: f.closes,
        min_gift: 1,
    };
    f.refused("creator", PieError::AlreadyInitialized, {
        let good = good.clone();
        move |c| c.try_initialize(good).unwrap_err()
    });

    let code = *f.code.as_hash();
    let fresh = call_as(&f.env, &addr("creator"), move || {
        deploy_contract(&sha256_static!("fresh"), &code)
    });
    f.env.advance_block();
    let most: Vec<ContractAddress> = (0..MAX_RECIPIENTS)
        .map(|k| addr(&format!("cause-{k}")))
        .collect();
    let with = |change: &dyn Fn(&mut Terms)| {
        let mut terms = good.clone();
        change(&mut terms);
        terms
    };
    let bad = [
        with(&|t| t.token = Address::new(ContractAddress::default())),
        with(&|t| t.token = Address::new(fresh)),
        with(&|t| t.recipients.truncate(MIN_RECIPIENTS - 1)),
        with(&|t| t.recipients = Recipients::new()),
        with(&|t| {
            t.recipients = Recipients::from_slice(&most).unwrap();
            t.recipients[MAX_RECIPIENTS - 1] = t.recipients[0];
        }),
        with(&|t| t.recipients[1] = ContractAddress::default()),
        with(&|t| t.recipients[2] = fresh),
        with(&|t| t.closes = start()),
        with(&|t| t.min_gift = 0),
    ];
    for terms in bad {
        call_as(&f.env, &addr("creator"), move || {
            let error = PieClient::new(&fresh).try_initialize(terms).unwrap_err();
            assert_eq!(error.try_as::<PieError>(), Some(PieError::InvalidTerms));
        });
    }
    call_as(&f.env, &addr("creator"), move || {
        PieClient::new(&fresh).initialize(good)
    });
}
