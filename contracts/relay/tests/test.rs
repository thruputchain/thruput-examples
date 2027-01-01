mod common;
use common::*;
use relay::seat_storage_cost;

fn relay_hash(env: &TestEnvironmentHandle) -> ContractHash<RelayClient> {
    ContractHash::of_mock(&relay::register_mock_contract(env))
}

// The bakery's members, enrolled, with a yes-or-no motion tabled.
fn bakery_fixture() -> (Test, Bakery, Motion) {
    let bakery = Bakery::new();
    let t = Test::new(relay_hash);
    t.enroll(&bakery.members());
    let motion = t.table(2);
    (t, bakery, motion)
}

#[test]
fn the_bakery_decides() {
    bakery_scenario(relay_hash);
}

// Without the freeze, Cal's switch would have carried Ana and Ben with it. Before the freeze, it
// does: that is what delegating to Cal means.
#[test]
fn a_switch_before_the_freeze_carries_the_delegators() {
    let (t, bakery, _) = bakery_fixture();
    bakery.before_the_freeze(&t);
    t.next_block();
    t.vote(bakery.cal, NO).assert_success();
    t.next_block();
    // No: Ana 3, Ben 2, Cal 1, Dee 2, Eve 1, Fay 1, Gus 1.
    assert_eq!(t.preview(), expected_outcome(&[0, 11], 0, Some(NO), 6, 2));
}

// After the freeze, a delegate's vote moves only its own weight. Its delegators keep following the
// vote it cast before the freeze, and have until the close to see that and vote themselves.
#[test]
fn a_delegate_cannot_switch_its_delegators_at_the_last_minute() {
    let (t, bakery, motion) = bakery_fixture();
    bakery.before_the_freeze(&t);
    t.at_freeze();
    t.vote(bakery.cal, NO).assert_success();
    t.next_block();
    assert_eq!(t.route(BEN).option, Some(YES));

    // Ben sees where his weight goes, and votes no himself. Ana's weight still passes through Ben
    // to Cal's vote from before the freeze: Ben's late vote is his alone.
    t.vote(bakery.ben, NO).assert_success();
    t.next_block();
    assert_eq!(t.route(ANA).option, Some(YES));
    t.at_close();
    t.tally().assert_success();
    t.next_block();
    // Yes: Ana 3. No: Ben 2, Cal 1, and Eve's side, 5.
    let expected = expected_outcome(&[3, 8], 0, Some(NO), 5, 2);
    assert_eq!(t.outcome(motion.id), Some(expected));
}

// A vote cast before the freeze can be changed or taken back until the freeze. After it, `retract`
// takes back only a late vote.
#[test]
fn a_vote_from_before_the_freeze_stands_after_it() {
    let (t, bakery, _) = bakery_fixture();
    t.vote(bakery.cal, YES).assert_success();
    t.next_block();
    t.retract(bakery.cal).assert_success();
    t.next_block();
    assert_eq!(t.route(CAL).option, None);
    t.vote(bakery.cal, YES).assert_success();

    t.at_freeze();
    t.vote(bakery.cal, NO).assert_success();
    t.next_block();
    assert_eq!(t.route(CAL).option, Some(NO));
    t.retract(bakery.cal).assert_success();
    t.next_block();
    assert_eq!(t.route(CAL).option, Some(YES));
    let ballot = t.member(CAL).ballot.unwrap();
    assert_eq!((ballot.vote, ballot.late), (Some(YES), None));
}

// A ranking changed after the freeze waits for the next motion: this one is counted with the
// ranking the member's delegators saw. Changing it again keeps the one from the freeze.
#[test]
fn a_new_ranking_waits_for_the_next_motion() {
    let (t, bakery, first) = bakery_fixture();
    bakery.before_the_freeze(&t);
    t.at_freeze();
    // Ben would now rather follow Eve, and then changes his mind again.
    t.delegate(bakery.ben, &[EVE]).assert_success();
    t.next_block();
    t.delegate(bakery.ben, &[EVE, CAL]).assert_success();
    t.next_block();
    assert_eq!(t.route(BEN).voter, Some(CAL));
    assert_eq!(t.route(ANA).voter, Some(CAL));
    t.at_close();
    t.tally().assert_success();
    t.next_block();
    assert_eq!(t.outcome(first.id).unwrap().totals.to_vec(), [6, 5]);

    // The next motion uses the new ranking, with nothing frozen left over.
    let second = t.table(2);
    assert_eq!(second.id, first.id + 1);
    t.vote(bakery.eve, NO).assert_success();
    t.next_block();
    assert_eq!(t.route(BEN).voter, Some(EVE));
    assert_eq!(t.route(ANA).voter, Some(EVE));
    t.delegate(bakery.ben, &[CAL]).assert_success();
    t.next_block();
    assert_eq!(t.member(BEN).frozen, None);
}

// Votes belong to one motion. Rankings carry over.
#[test]
fn votes_end_with_their_motion_and_rankings_carry_over() {
    let (t, bakery, _) = bakery_fixture();
    bakery.before_the_freeze(&t);
    t.at_close();
    t.tally().assert_success();
    t.next_block();
    t.table(2);
    // Nobody has voted on the second motion, so no chain reaches a vote.
    assert_eq!(t.preview(), expected_outcome(&[0, 0], 11, None, 0, 0));
    t.vote(bakery.cal, NO).assert_success();
    t.next_block();
    assert_eq!(t.route(ANA).option, Some(NO));
}

// A whole assembly votes and delegates in one block: each member writes only its own record.
#[test]
fn a_crowd_acts_in_one_block() {
    crowd(relay_hash, 300);
}

// The count depends on the members' records, not on the order their changes were committed in.
// The same 120 votes and rankings, all executed in one block before any commits, are committed in
// opposite orders in two assemblies, and the outcomes agree with each other and with the count of
// the records alone.
#[test]
fn the_order_of_a_blocks_changes_does_not_matter() {
    const MEMBERS: u32 = 120;
    let members = named("member", MEMBERS);
    let weights: Vec<(ContractAddress, u32)> = members.iter().map(|&m| (m, 1)).collect();
    let acts = random_acts(&mut Rng::new(5), MEMBERS, 3, 2);

    let mut outcomes = Vec::new();
    for reverse in [false, true] {
        let t = Test::new(relay_hash);
        t.enroll(&weights);
        t.table(2);
        let mut uncommitted: Vec<MockTransactionHandler> = members
            .iter()
            .zip(&acts)
            .map(|(&member, act)| match act.clone() {
                Act::Vote(option) => t.uncommitted(member, move |c| c.vote(option)),
                Act::Delegate(delegates) => {
                    let delegates = ranking(&delegates);
                    t.uncommitted(member, move |c| c.delegate(delegates))
                }
            })
            .collect();
        if reverse {
            uncommitted.reverse();
        }
        for tx in &mut uncommitted {
            let committed = tx.try_commit_transaction();
            assert_eq!(committed, TryCommitResult::Ok);
        }
        drop(uncommitted);
        t.at_close();
        outcomes.push(t.call(who("teller"), |c| c.tally()));
    }
    assert_eq!(outcomes[0], outcomes[1]);
    assert_eq!(outcomes[0], count_votes(&electors(&acts), 2));
}

// A member's two different changes in one block conflict, since both rewrite its one record, and
// the second is left out of the block. The same change sent twice merges.
#[test]
fn a_members_changes_in_one_block_conflict_unless_alike() {
    let (t, bakery, _) = bakery_fixture();
    t.vote(bakery.ana, YES).assert_success();
    t.delegate(bakery.ana, &[BEN]).assert_commit_failed();
    t.next_block();
    assert_eq!(t.member(ANA).delegates.as_slice(), &[] as &[Seat]);

    t.vote(bakery.ana, NO).assert_success();
    t.vote(bakery.ana, NO).assert_success();
    t.next_block();
    assert_eq!(t.route(ANA).option, Some(NO));
}

// Tallies write the same outcome whoever runs them, and move nothing, so two in one block merge. A
// tally in a later block is refused.
#[test]
fn tallies_in_one_block_merge() {
    let (t, bakery, motion) = bakery_fixture();
    bakery.before_the_freeze(&t);
    t.at_close();
    let first = t.call(who("teller"), |c| c.tally());
    let second = t.call(who("someone else"), |c| c.tally());
    assert_eq!(first, second);
    t.next_block();
    assert_eq!(t.outcome(motion.id), Some(first));
    refused(t.tally(), RelayError::AlreadyTallied);
}

// The chair may not rush a motion: its freeze is at least the notice away, and its close at least
// the quiet period after that. A motion offers two options to eight.
#[test]
fn a_motion_gives_members_time() {
    let bakery = Bakery::new();
    let t = Test::new(relay_hash);
    t.enroll(&bakery.members());
    let now = time(t.now());
    let table = |options: u32, freeze: TimePoint, close: TimePoint| {
        t.tx(who("chair"), move |c| {
            c.table(subject("Open on Sundays"), options, freeze, close)
        })
    };
    let freeze = now + NOTICE;
    let close = freeze + QUIET;
    let second = TimeSpan::from_secs(1);
    for (options, freeze, close) in [
        (MIN_OPTIONS, freeze - second, close),
        (MIN_OPTIONS, freeze, close - second),
        (MIN_OPTIONS - 1, freeze, close),
        (MAX_OPTIONS + 1, freeze, close),
    ] {
        refused(table(options, freeze, close), RelayError::InvalidMotion);
    }
    table(MAX_OPTIONS, freeze, close).assert_success();
}

// One motion at a time: while one is pending, the chair can neither table another nor change the
// roster, so the count's electorate is the one that was there when it was tabled.
#[test]
fn a_pending_motion_fixes_the_roster_and_the_agenda() {
    let (t, _, motion) = bakery_fixture();
    let newcomer = Enrollee {
        member: who("newcomer"),
        weight: 1,
    };
    let enroll = || {
        t.tx(who("chair"), move |c| {
            c.enroll(vec![newcomer].try_into().unwrap())
        })
    };
    let table = || {
        let freeze = time(t.now()) + NOTICE;
        t.tx(who("chair"), move |c| {
            c.table(subject("Buy a new oven"), 2, freeze, freeze + QUIET)
        })
    };
    refused(enroll(), RelayError::MotionPending);
    refused(table(), RelayError::MotionPending);
    t.at_close();
    t.tally().assert_success();
    t.next_block();
    enroll().assert_success();
    t.next_block();
    table().assert_success();
    t.next_block();
    assert_eq!(t.motion().unwrap().id, motion.id + 1);
}

// Only the chair enrolls and tables, only members vote and delegate, and anyone tallies.
#[test]
fn who_may_do_what() {
    let (t, bakery, _) = bakery_fixture();
    let stranger = who("stranger");
    let enrollee = Enrollee {
        member: stranger,
        weight: 1,
    };
    let enroll = t.tx(bakery.ana, move |c| {
        c.enroll(vec![enrollee].try_into().unwrap())
    });
    refused(enroll, RelayError::NotChair);
    let freeze = time(t.now()) + NOTICE;
    let table = t.tx(bakery.ana, move |c| {
        c.table(subject("Close on Mondays"), 2, freeze, freeze + QUIET)
    });
    refused(table, RelayError::NotChair);
    refused(t.vote(stranger, YES), RelayError::NotMember);
    refused(t.delegate(stranger, &[ANA]), RelayError::NotMember);
    refused(t.retract(stranger), RelayError::NotMember);
    t.at_close();
    t.tx(stranger, |c| c.tally()).assert_success();
}

// Votes are taken until the close, for an option the motion offers. Tallies wait for the close.
#[test]
fn votes_until_the_close_and_tallies_after() {
    let (t, bakery, _) = bakery_fixture();
    refused(t.vote(bakery.ana, 2), RelayError::InvalidOption);
    t.at(seconds(t.motion().unwrap().close) - 1);
    t.vote(bakery.ana, YES).assert_success();
    refused(t.tally(), RelayError::VotingOpen);
    t.at_close();
    refused(t.vote(bakery.ben, YES), RelayError::VotingClosed);
    refused(t.retract(bakery.ana), RelayError::VotingClosed);
    t.tally().assert_success();
}

// A member may rank up to three others, each once. Not itself, and not an empty seat.
#[test]
fn a_ranking_names_other_members_once_each() {
    let (t, bakery, _) = bakery_fixture();
    for delegates in [&[ANA][..], &[BEN, BEN], &[BEN, 7]] {
        refused(
            t.delegate(bakery.ana, delegates),
            RelayError::InvalidDelegates,
        );
    }
    t.delegate(bakery.ana, &[BEN, CAL, GUS]).assert_success();
    t.next_block();
    t.delegate(bakery.ana, &[]).assert_success();
}

// Enrolling refuses a member twice, a zero weight, weights that add up past a `u32`, and more than
// `MAX_MEMBERS` members.
#[test]
fn the_roster_has_limits() {
    let t = Test::new(relay_hash);
    let enroll = |enrollees: Vec<Enrollee>| {
        t.tx(who("chair"), move |c| {
            c.enroll(enrollees.try_into().unwrap())
        })
    };
    let one = |name: &str, weight: u32| Enrollee {
        member: who(name),
        weight,
    };
    for (enrollees, error) in [
        (
            vec![one("ana", 1), one("ana", 1)],
            RelayError::AlreadyMember,
        ),
        (vec![one("ana", 0)], RelayError::InvalidWeight),
        (
            vec![one("ana", u32::MAX), one("ben", 1)],
            RelayError::InvalidWeight,
        ),
    ] {
        refused(enroll(enrollees), error);
    }
    enroll(vec![one("ana", u32::MAX - 1), one("ben", 1)]).assert_success();
    t.next_block();
    refused(enroll(vec![one("ana", 1)]), RelayError::AlreadyMember);

    let t = Test::new(relay_hash);
    let members: Vec<(ContractAddress, u32)> = named("member", MAX_MEMBERS)
        .into_iter()
        .map(|m| (m, 1))
        .collect();
    t.enroll(&members);
    let newcomer = Enrollee {
        member: who("newcomer"),
        weight: 1,
    };
    let full = t.tx(who("chair"), move |c| {
        c.enroll(vec![newcomer].try_into().unwrap())
    });
    refused(full, RelayError::AssemblyFull);
}

// An assembly starts once, with a notice and a quiet period.
#[test]
fn an_assembly_is_initialized_once() {
    let t = Test::new(relay_hash);
    let terms = Terms {
        chair: who("chair"),
        notice: NOTICE,
        quiet: QUIET,
    };
    refused(
        t.tx(who("chair"), move |c| c.initialize(terms)),
        RelayError::AlreadyInitialized,
    );

    let env = TestEnvironment::no_cost();
    let code = relay_hash(&env);
    for (notice, quiet) in [(TimeSpan::ZERO, QUIET), (NOTICE, TimeSpan::ZERO)] {
        let r = env.transact(|tx| {
            tx.call(&who("chair")).run(move || {
                let relay = code.deploy(&DeployNonce::new([2; 32].into()));
                relay.client().initialize(Terms {
                    chair: who("chair"),
                    notice,
                    quiet,
                });
            })
        });
        refused(r, RelayError::InvalidTerms);
    }
}

// Storage is paid for out of the assembly's native tokens. Enrollment creates a seat's storage,
// and members only rewrite their own records, up to the largest a record can be. So
// `seat_storage_cost` a seat covers every member ranking three delegates, voting, ranking three
// others after the freeze and voting late.
#[test]
fn members_never_cost_more_than_their_seats() {
    const COUNT: u32 = 64;
    // Enough for the assembly's own values: its terms, the motion, and an outcome.
    const RESERVE: i128 = 1_000_000;
    let env = TestEnvironment::default();
    let chair = who("chair");
    env.setup_grant_storage_tokens(&chair, 1_000_000_000);
    env.setup_grant_storage_tokens(&ADDRESS_NATIVE_TOKEN, 1_000_000_000);
    let costs = env.get_current_cost_model().as_xdr();
    let per_seat = seat_storage_cost(
        costs.base_data_item_cost.into(),
        costs.bytestring_cost_per_byte.into(),
    );
    let t = Test::start(env, relay_hash, RESERVE);
    let relay = *t.relay;
    let held = || {
        t.call(who("viewer"), move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&relay)
        })
    };
    let members: Vec<(ContractAddress, u32)> =
        named("member", COUNT).into_iter().map(|m| (m, 1)).collect();

    // Without tokens for its seats, the assembly cannot enroll.
    let enrollees: Vec<Enrollee> = members
        .iter()
        .map(|&(member, weight)| Enrollee { member, weight })
        .collect();
    let mut unfunded = t.uncommitted(chair, move |c| {
        c.enroll(enrollees.try_into().unwrap());
    });
    let committed = unfunded.try_commit_transaction();
    assert_eq!(conflicts(&committed), [DbConflictCode::InsufficientFunds]);
    drop(unfunded);
    t.next_block();

    // The first enrollment also creates the roster's own values: its lengths and its total
    // weight. The reserve pays for those; seats are measured from the second.
    let funds = per_seat * i128::from(COUNT + 1);
    t.call(chair, move |_| {
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&relay, funds)
    });
    t.next_block();
    t.enroll(&[(who("founder"), 1)]);
    let budget = per_seat * i128::from(COUNT);
    let before_enrolling = held();
    t.enroll(&members);
    let enrolled = held();
    t.table(MAX_OPTIONS);
    let tabled = held();

    // Every member ranks three others and votes; after the freeze, each ranks three more, and
    // votes late.
    let rank = |seat: Seat, shift: u32| -> Vec<Seat> {
        (1..=MAX_RANKS)
            .map(|k| 1 + (seat + k + shift) % COUNT)
            .collect()
    };
    for (&(member, _), seat) in members.iter().zip(0..) {
        t.delegate(member, &rank(seat, 0)).assert_success();
    }
    t.next_block();
    for &(member, _) in &members {
        t.vote(member, MAX_OPTIONS - 1).assert_success();
    }
    t.at_freeze();
    for (&(member, _), seat) in members.iter().zip(0..) {
        t.delegate(member, &rank(seat, MAX_RANKS)).assert_success();
    }
    t.next_block();
    for &(member, _) in &members {
        t.vote(member, MAX_OPTIONS - 1).assert_success();
    }
    t.next_block();
    let record = t.member(1);
    assert!(record.frozen.is_some() && record.ballot.unwrap().late.is_some());

    let seats = (before_enrolling - enrolled) + (tabled - held());
    assert!(seats <= budget, "{seats} > {budget}");
    println!("{COUNT} seats at their largest: {seats} of {budget} base units");
}

// The codes of the conflicts that kept a transaction out of its block.
fn conflicts(result: &TryCommitResult) -> Vec<DbConflictCode> {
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
