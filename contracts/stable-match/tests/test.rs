//! The match on the mock executor: what it computes, in any order, and what it refuses.

mod common;

use common::*;
use stable_match::*;
use thruput_sdk::*;

// Keep the mock registration alive for as long as the match runs on it.
struct Run {
    _code: MockContract,
    f: Fixture,
}

fn new_match() -> Run {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let f = Fixture::new(env, ContractHash::of_mock(&code));
    Run { _code: code, f }
}

/// Run `instance` to the end, cranked `cranking`'s way, and return each applicant's program.
fn run(instance: &Instance, cranking: Cranking) -> Vec<Option<usize>> {
    let run = new_match();
    run.f.enter(instance);
    run.f.settle(instance, cranking);
    run.f.placed(instance)
}

// Three applicants and three programs of one seat each. Applicants 1 and 2 both want program 0
// most; it keeps 2, whom it ranks higher. Applicant 1 is turned down twice before program 2 takes
// them.
fn textbook() -> Instance {
    Instance {
        seats: vec![1, 1, 1],
        choices: vec![vec![1, 0, 2], vec![0, 1, 2], vec![0, 1, 2]],
        rankings: vec![
            Some(vec![0, 2, 1]),
            Some(vec![2, 0, 1]),
            Some(vec![0, 2, 1]),
        ],
    }
}

#[test]
fn the_textbook_match() {
    let instance = textbook();
    let run = new_match();
    let f = &run.f;
    f.enter(&instance);
    assert!(!f.view(|c| c.has_mail(program(2))));

    // Crank the three programs in one block, in order. Each reads the letters the cranks before
    // it posted: program 2 has no mail at the block's start, and reads applicant 1's.
    let contract = f.contract();
    let cranker = ContractAddress::named("cranker");
    let crank = |j: usize| {
        let result = f.transact(&cranker, |c| c.crank(program(j)));
        result.assert_success();
        let read: u32 = result.assert_return_as();
        let held = result.filter_events::<Held>(&contract).len();
        let released = result.filter_events::<Released>(&contract).len();
        (read, held, released)
    };
    // Program 0 seats applicant 1, then lets them go for applicant 2.
    assert_eq!(crank(0), (2, 2, 1));
    // Program 1 seats applicant 0, and turns down applicant 1.
    assert_eq!(crank(1), (2, 1, 0));
    // Program 2 seats applicant 1.
    assert_eq!(crank(2), (1, 1, 0));
    f.env.advance_block();

    assert!(f.view(|c| c.settled()));
    assert_eq!(f.placed(&instance), vec![Some(1), Some(2), Some(0)]);
    assert_eq!(instance.deferred_acceptance(), f.placed(&instance));
}

#[test]
fn any_crank_order_gives_the_same_stable_match() {
    for seed in 0..6 {
        let instance = Instance::random(seed, 14, 5);
        let expected = instance.deferred_acceptance();
        assert_eq!(instance.blocking_pair(&expected), None);
        for cranking in [
            Cranking::AllAtOnce,
            Cranking::AllAtOnceReversed,
            Cranking::OneAtATime(seed),
            Cranking::Random(seed),
        ] {
            assert_eq!(
                run(&instance, cranking),
                expected,
                "seed {seed}, cranked {cranking:?}"
            );
        }
    }
}

#[test]
fn openings_share_a_block_and_count_who_is_unsettled() {
    let run = new_match();
    let instance = Instance::random(7, 20, 4);
    // `enter` opens every list in one block, each in its own transaction, and requires each to
    // commit: their letters go to shared mailboxes and their counts to one counter, and neither
    // conflicts.
    run.f.enter(&instance);
    assert_eq!(run.f.view(|c| c.unsettled()), 20);
    assert!(!run.f.view(|c| c.settled()));
    assert_eq!(run.f.view(|c| c.phase()), Phase::Running);
}

#[test]
fn every_programs_crank_commits_in_one_block() {
    let run = new_match();
    // Everyone wants program 0 first, and it takes nobody: everyone moves on to their second
    // choice, one of the other three.
    let instance = Instance {
        seats: vec![1, 2, 2, 2],
        choices: (0..8).map(|i| vec![0, 1 + i % 3]).collect(),
        rankings: vec![
            Some(vec![]),
            Some((0..8).collect()),
            Some((0..8).collect()),
            Some((0..8).collect()),
        ],
    };
    run.f.enter(&instance);

    // All four cranks in one block, and all four commit. Program 0's crank posts letters to the
    // others' mailboxes; their cranks, ordered after it in the block, read them.
    let read: Vec<u32> = (0..4)
        .map(|j| {
            let cranker = ContractAddress::named(&format!("cranker {j}"));
            let result = run.f.transact(&cranker, |c| c.crank(program(j)));
            result.assert_success();
            result.assert_return_as()
        })
        .collect();
    assert_eq!(read, vec![8, 3, 3, 2]);
    run.f.env.advance_block();
    assert!(run.f.view(|c| c.settled()));
    assert_eq!(run.f.placed(&instance), instance.deferred_acceptance());
}

#[test]
fn a_second_crank_of_a_program_in_its_block_does_not_commit() {
    let run = new_match();
    let instance = textbook();
    run.f.enter(&instance);
    let cranker = ContractAddress::named("cranker");
    run.f
        .transact(&cranker, |c| c.crank(program(0)))
        .assert_success();
    // The second reads the same mail, from the block's snapshot, but only one transaction a block
    // may read from a mailbox.
    let second = run.f.transact(&cranker, |c| c.crank(program(0)));
    assert_eq!(second.assert_return_as::<u32>(), 2);
    second.assert_commit_failed_nondeterministically();
}

#[test]
fn a_crank_reads_one_batch_at_most() {
    let run = new_match();
    let applicants = CRANK_BATCH as usize + 4;
    let instance = Instance {
        seats: vec![MAX_SEATS],
        choices: vec![vec![0]; applicants],
        rankings: vec![Some((0..applicants).collect())],
    };
    run.f.enter(&instance);
    let cranker = ContractAddress::named("cranker");
    assert_eq!(run.f.call(&cranker, |c| c.crank(program(0))), CRANK_BATCH);
    run.f.env.advance_block();
    assert_eq!(run.f.call(&cranker, |c| c.crank(program(0))), 4);
    run.f.env.advance_block();
    // An empty mailbox: the crank reads nothing, and writes nothing.
    assert_eq!(run.f.call(&cranker, |c| c.crank(program(0))), 0);
    assert!(run.f.view(|c| c.settled()));
    // The program kept the applicants it ranks highest.
    let mut kept: Vec<u32> = run
        .f
        .view(|c| c.seats(program(0)))
        .0
        .iter()
        .map(|s| s.rank)
        .collect();
    kept.sort();
    assert_eq!(kept, (0..MAX_SEATS).collect::<Vec<_>>());
}

#[test]
fn an_applicant_everyone_turns_down_is_unplaced() {
    let run = new_match();
    let instance = Instance {
        seats: vec![1, 1],
        choices: vec![vec![0, 1], vec![0, 1]],
        // Program 1 ranks only applicant 0, and program 0 prefers 0 too.
        rankings: vec![Some(vec![0, 1]), Some(vec![0])],
    };
    run.f.enter(&instance);
    let cranker = ContractAddress::named("cranker");
    run.f.call(&cranker, |c| c.crank(program(0)));
    run.f.env.advance_block();
    let result = run.f.transact(&cranker, |c| c.crank(program(1)));
    result.assert_success();
    assert_eq!(result.filter_events::<Unplaced>(&run.f.contract()).len(), 1);
    run.f.env.advance_block();
    assert!(run.f.view(|c| c.settled()));
    assert_eq!(run.f.placed(&instance), vec![Some(0), None]);
}

#[test]
fn a_program_that_never_opens_turns_everyone_down() {
    let instance = Instance {
        seats: vec![2, 2],
        choices: vec![vec![0, 1], vec![0, 1], vec![0]],
        rankings: vec![None, Some(vec![2, 1, 0])],
    };
    let placed = run(&instance, Cranking::AllAtOnce);
    assert_eq!(placed, vec![Some(1), Some(1), None]);
    assert_eq!(placed, instance.deferred_acceptance());
}

// Applicant 0's true preferences are programs 0, then 1, then 2, and the truth gets them their
// last choice. No other list -- any order, any subset -- gets them more: deferred acceptance is
// strategy-proof for the side that applies (Dubins and Freedman, 1981; Roth, 1982).
#[test]
fn an_applicant_does_best_by_telling_the_truth() {
    let truth = vec![0, 1, 2];
    let instance = |choices: Vec<usize>| Instance {
        seats: vec![1, 1, 1],
        choices: vec![choices, vec![0, 2, 1], vec![1, 0, 2], vec![0, 1]],
        rankings: vec![
            Some(vec![3, 0, 1, 2]),
            Some(vec![2, 0, 3, 1]),
            Some(vec![0, 1, 2]),
        ],
    };
    // Where a program is in the truth: lower is better, and unplaced is worst.
    let worth = |placed: Option<usize>| {
        placed.map_or(truth.len(), |p| truth.iter().position(|&x| x == p).unwrap())
    };
    let honest = worth(run(&instance(truth.clone()), Cranking::AllAtOnce)[0]);
    assert_eq!(honest, 2);

    let lists = arrangements(truth.len());
    assert_eq!(lists.len(), 15);
    for list in lists {
        let placed = run(&instance(list.clone()), Cranking::AllAtOnce);
        assert!(worth(placed[0]) >= honest, "{list:?} beat the truth");
    }
}

// Every list of distinct programs from `0..n`, of every length from 1 to `n`.
fn arrangements(n: usize) -> Vec<Vec<usize>> {
    let mut lists = Vec::new();
    let mut frontier = vec![Vec::new()];
    for _ in 0..n {
        frontier = frontier
            .iter()
            .flat_map(|list: &Vec<usize>| {
                (0..n)
                    .filter(|p| !list.contains(p))
                    .map(|p| [list.as_slice(), &[p]].concat())
            })
            .collect();
        lists.extend(frontier.iter().cloned());
    }
    lists
}

// Why the lists are sealed. Program 0 ranks applicant 0 first, but deferred acceptance gives it
// applicant 2. A program that could read everyone's choices before writing its own ranking would
// see that ranking applicant 0 alone turns 2 away, and starts a chain of applications that ends
// with 0 at its door. Sealed, it cannot see that, and a ranking cut short risks an empty seat.
#[test]
fn a_program_that_could_read_the_choices_would_cut_its_ranking() {
    let mut instance = textbook();
    assert_eq!(run(&instance, Cranking::AllAtOnce)[2], Some(0));
    instance.rankings[0] = Some(vec![0]);
    assert_eq!(
        run(&instance, Cranking::AllAtOnce),
        vec![Some(0), Some(2), Some(1)]
    );
}

#[test]
fn the_contract_seals_as_a_client_does() {
    let run = new_match();
    let who = applicant(0);
    let choices = addresses(&[2, 0, 1], program);
    let contract = run.f.contract();
    let on_chain = run
        .f
        .view(|_| choices_seal(&contract, &who, &salt(&who), &choices));
    assert_eq!(on_chain, run.f.choices_seal(&who, &choices));
    let on_chain = run
        .f
        .view(|_| ranking_seal(&contract, &who, &salt(&who), &choices));
    assert_eq!(on_chain, run.f.ranking_seal(&who, &choices));
    assert_ne!(
        run.f.choices_seal(&who, &choices),
        run.f.ranking_seal(&who, &choices)
    );
}

#[test]
fn a_seal_opens_only_with_its_list_salt_and_owner() {
    let run = new_match();
    let f = &run.f;
    let instance = Instance {
        seats: vec![1, 1],
        choices: vec![vec![0, 1], vec![1]],
        rankings: vec![Some(vec![0, 1]), Some(vec![1, 0])],
    };
    f.admit(&instance);
    let alice = applicant(0);
    let bob = applicant(1);
    let alices = addresses(&[0, 1], program);
    let seal = f.choices_seal(&alice, &alices);
    f.call(&alice, |c| c.seal_choices(seal));
    // Bob copies Alice's seal; it names her, so he cannot open it.
    f.call(&bob, |c| c.seal_choices(seal));
    f.env.advance_block_at(sealing_ends());

    f.refuse(&alice, MatchError::WrongSeal, |c| {
        c.open_choices(VecM(addresses(&[1, 0], program)), salt(&alice))
    });
    f.refuse(&alice, MatchError::WrongSeal, |c| {
        c.open_choices(VecM(alices.clone()), salt(&bob))
    });
    f.refuse(&bob, MatchError::WrongSeal, |c| {
        c.open_choices(VecM(alices.clone()), salt(&alice))
    });
    f.call(&alice, |c| {
        c.open_choices(VecM(alices.clone()), salt(&alice))
    });
    f.env.advance_block();
    f.refuse(&alice, MatchError::AlreadyOpened, |c| {
        c.open_choices(VecM(alices.clone()), salt(&alice))
    });
}

#[test]
fn a_second_opening_in_the_same_block_does_not_commit() {
    let run = new_match();
    let f = &run.f;
    let instance = Instance {
        seats: vec![1],
        choices: vec![vec![0]],
        rankings: vec![Some(vec![0])],
    };
    f.admit(&instance);
    f.seal(&instance);
    f.env.advance_block_at(sealing_ends());
    let who = applicant(0);
    let open = |c: StableMatchClient| c.open_choices(VecM(vec![program(0)]), salt(&who));
    f.transact(&who, open).assert_success();
    // Without the exclusive write, both would commit: two letters for one applicant.
    f.transact(&who, open)
        .assert_commit_failed_nondeterministically();
    f.env.advance_block();
    assert_eq!(f.view(|c| c.unsettled()), 1);
}

#[test]
fn lists_must_name_admitted_programs_once() {
    let run = new_match();
    let f = &run.f;
    let instance = Instance {
        seats: vec![1, 1],
        choices: vec![vec![0, 1]],
        rankings: vec![Some(vec![0]), Some(vec![0])],
    };
    f.admit(&instance);
    f.env.advance_block_at(sealing_ends());
    // Choices are checked before the seal is.
    let who = applicant(0);
    for (list, error) in [
        (vec![], MatchError::InvalidList),
        (vec![0, 1, 0], MatchError::InvalidList),
        (vec![0, 5], MatchError::NotAdmitted),
    ] {
        let choices = VecM(addresses(&list, program));
        f.refuse(&who, error, |c| c.open_choices(choices, salt(&who)));
    }

    // A ranking may not name an applicant twice.
    let run = new_match();
    let f = &run.f;
    f.admit(&instance);
    let doubled = addresses(&[0, 0], applicant);
    let seal = f.ranking_seal(&program(0), &doubled);
    f.call(&program(0), |c| c.seal_ranking(seal));
    f.env.advance_block_at(sealing_ends());
    f.refuse(&program(0), MatchError::InvalidList, |c| {
        c.open_ranking(VecM(doubled.clone()), salt(&program(0)))
    });
}

#[test]
fn each_call_has_its_phase() {
    let run = new_match();
    let f = &run.f;
    let instance = textbook();
    let cranker = ContractAddress::named("cranker");
    let who = applicant(0);
    let choices = VecM(addresses(&instance.choices[0], program));

    // Sealing: no opening, no cranking.
    assert_eq!(f.view(|c| c.phase()), Phase::Sealing);
    f.refuse(&cranker, MatchError::WrongPhase, |c| c.crank(program(0)));
    f.admit(&instance);
    f.seal(&instance);
    f.refuse(&who, MatchError::WrongPhase, |c| {
        c.open_choices(choices.clone(), salt(&who))
    });

    // Opening: no admitting, no sealing, no cranking.
    f.env.advance_block_at(sealing_ends());
    assert_eq!(f.view(|c| c.phase()), Phase::Opening);
    f.refuse(&organizer(), MatchError::WrongPhase, |c| {
        c.admit_applicant(applicant(9))
    });
    f.refuse(&who, MatchError::WrongPhase, |c| {
        c.seal_choices(SHA256Hash::default())
    });
    f.refuse(&cranker, MatchError::WrongPhase, |c| c.crank(program(0)));

    // Running: no opening.
    f.env.advance_block_at(opening_ends());
    assert_eq!(f.view(|c| c.phase()), Phase::Running);
    f.refuse(&who, MatchError::WrongPhase, |c| {
        c.open_choices(choices.clone(), salt(&who))
    });
    // Nobody opened, so nobody applied: the match is settled, and empty.
    assert!(f.view(|c| c.settled()));
}

#[test]
fn only_the_organizer_admits_and_only_once() {
    let run = new_match();
    let f = &run.f;
    let stranger = ContractAddress::named("stranger");
    f.refuse(&stranger, MatchError::NotOrganizer, |c| {
        c.admit_applicant(stranger)
    });
    f.refuse(&stranger, MatchError::NotOrganizer, |c| {
        c.admit_program(stranger, 1)
    });
    f.refuse(&organizer(), MatchError::InvalidSeats, |c| {
        c.admit_program(program(0), 0)
    });
    f.refuse(&organizer(), MatchError::InvalidSeats, |c| {
        c.admit_program(program(0), MAX_SEATS + 1)
    });
    f.call(&organizer(), |c| c.admit_program(program(0), 1));
    f.call(&organizer(), |c| c.admit_applicant(applicant(0)));
    f.env.advance_block();
    f.refuse(&organizer(), MatchError::AlreadyAdmitted, |c| {
        c.admit_program(program(0), 2)
    });
    // Admitting again would wipe the applicant's seal.
    f.refuse(&organizer(), MatchError::AlreadyAdmitted, |c| {
        c.admit_applicant(applicant(0))
    });
    // Only the admitted seal.
    f.refuse(&stranger, MatchError::NotAdmitted, |c| {
        c.seal_choices(SHA256Hash::default())
    });
    f.refuse(&stranger, MatchError::NotAdmitted, |c| {
        c.seal_ranking(SHA256Hash::default())
    });
}

#[test]
fn a_match_starts_once_on_a_schedule_in_order() {
    let run = new_match();
    let f = &run.f;
    f.refuse(&organizer(), MatchError::AlreadyInitialized, |c| {
        c.initialize(Schedule {
            organizer: organizer(),
            sealing_ends: sealing_ends(),
            opening_ends: opening_ends(),
        })
    });

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    env.advance_block_at(start());
    let schedules = [
        (start(), opening_ends()),
        (opening_ends(), sealing_ends()),
        (sealing_ends(), sealing_ends()),
    ];
    for (sealing_ends, opening_ends) in schedules {
        let result = env.transact(|tx| {
            tx.call(&organizer()).run(std::panic::AssertUnwindSafe(|| {
                let address = ContractHash::<StableMatchClient>::of_mock(&code)
                    .deploy(&DeployNonce::new(sha256_static!("stable-match")));
                address.client().initialize(Schedule {
                    organizer: organizer(),
                    sealing_ends,
                    opening_ends,
                })
            }))
        });
        assert_eq!(
            result.assert_abort_as::<MatchError>(),
            MatchError::InvalidSchedule
        );
    }
}
