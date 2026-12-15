//! The game on its own, as a client runs it off the chain: matches, the round robin, the ecology
//! and the split of the pool.

mod common;

use common::*;
use dilemma::game::*;

// A small generator for the tests' random machines and pools.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn machine(&mut self) -> Machine {
        let mut machine = always_cooperate();
        for state in 0..STATES {
            machine.moves[state] = (self.next() % 2) as u8;
            machine.on_cooperate[state] = (self.next() % STATES as u64) as u8;
            machine.on_defect[state] = (self.next() % STATES as u64) as u8;
        }
        machine
    }
}

fn results_of(field: &[Machine], noise: u32, seed: u64) -> Results {
    tournament(field, 200, noise, seed, MAX_GENERATIONS)
}

/////////////////////// Matches ////////////////////////////////////////////////////////////////////

// Temptation beats reward beats punishment beats the sucker's payoff, and taking turns exploiting
// each other is worse than cooperating: a dilemma.
#[test]
fn axelrods_payoffs_make_a_dilemma() {
    const { assert!(TEMPTATION > REWARD && REWARD > PUNISHMENT && PUNISHMENT > SUCKER) };
    const { assert!(2 * REWARD > TEMPTATION + SUCKER) };
    assert_eq!(payoff(false, false), REWARD);
    assert_eq!(payoff(false, true), SUCKER);
    assert_eq!(payoff(true, false), TEMPTATION);
    assert_eq!(payoff(true, true), PUNISHMENT);
}

#[test]
fn classic_matches_score_as_axelrod_counted() {
    let match_of = |a: Machine, b: Machine| play(&a, &b, 200, 0, 0);
    assert_eq!(match_of(tit_for_tat(), tit_for_tat()), (600, 600));
    assert_eq!(match_of(always_cooperate(), always_defect()), (0, 1000));
    // Tit for Tat is exploited once, then punishes.
    assert_eq!(match_of(tit_for_tat(), always_defect()), (199, 204));
    // Pavlov alternates against a defector: a sucker's payoff, then a punishment, and again.
    assert_eq!(match_of(pavlov(), always_defect()), (100, 600));
    // Two rounds of trust, then Grim defects for good against an alternator.
    assert_eq!(match_of(grim(), alternator()), (597, 107));
    // Suspicious Tit for Tat and Tit for Tat echo each other's defections forever.
    assert_eq!(
        match_of(suspicious_tit_for_tat(), tit_for_tat()),
        (500, 500)
    );
}

// Tit for Tat never scores more than the machine it plays: it defects only after a defection.
// Yet it wins the tournament below.
#[test]
fn tit_for_tat_never_outscores_its_opponent() {
    let mut random = Random(0x5eed);
    for _ in 0..2_000 {
        let other = random.machine();
        let (tit, theirs) = play(&tit_for_tat(), &other, 200, 0, 0);
        assert!(tit <= theirs, "{other:?}");
    }
}

#[test]
fn a_machine_must_name_its_moves_and_states() {
    assert!(tit_for_tat().is_valid());
    let mut bad_move = tit_for_tat();
    bad_move.moves[3] = 2;
    assert!(!bad_move.is_valid());
    let mut bad_state = tit_for_tat();
    bad_state.on_cooperate[15] = STATES as u8;
    assert!(!bad_state.is_valid());
}

// At full noise every move slips: two cooperators play as two defectors.
#[test]
fn full_noise_flips_every_move() {
    let (a, b) = play(
        &always_cooperate(),
        &always_cooperate(),
        200,
        NOISE_SCALE,
        7,
    );
    assert_eq!((a, b), (200 * PUNISHMENT, 200 * PUNISHMENT));
}

// At 10% noise, a cooperator against a cooperator expects 0.81 rewards, 0.09 sucker's payoffs,
// 0.09 temptations and 0.01 punishments a round: 2.89 points. Over a thousand matches of 200 rounds
// it scores within half a percent of that.
#[test]
fn noise_slips_as_often_as_it_says() {
    let matches = 1_000;
    let total: u64 = (0..matches)
        .map(|seed| u64::from(play(&always_cooperate(), &always_cooperate(), 200, 1_000, seed).0))
        .sum();
    let expected = 289 * 200 * matches / 100;
    assert!(
        total.abs_diff(expected) * 200 < expected,
        "{total} against {expected}"
    );
}

// Without noise, the seed changes nothing.
#[test]
fn without_noise_every_match_is_the_same() {
    let mut random = Random(0xdeed);
    for seed in 0..50 {
        let (a, b) = (random.machine(), random.machine());
        assert_eq!(play(&a, &b, 200, 0, seed), play(&a, &b, 200, 0, 0));
    }
}

/////////////////////// The tournament ////////////////////////////////////////////////////////////

// Eight classic strategies, as in Axelrod's tournaments: Tit for Tat scores the most in the round
// robin, and has the largest population at the end. The exploiters die out.
#[test]
fn tit_for_tat_wins_the_classics() {
    let field = classics();
    let machines: Vec<Machine> = field.iter().map(|&(_, machine)| machine).collect();
    let results = results_of(&machines, 0, 0);
    let tit = field
        .iter()
        .position(|&(name, _)| name == "tit for tat")
        .unwrap();
    assert_eq!(leader(&results.shares[..8]), Some(tit));
    assert_eq!(results.totals[..8].iter().max(), Some(&results.totals[tit]));
    for (i, &(name, _)) in field.iter().enumerate() {
        let extinct = ["always defect", "suspicious tit for tat", "alternator"].contains(&name);
        assert_eq!(results.shares[i] == 0, extinct, "{name}");
    }
}

// Always Defect wins the round robin against Always Cooperate and Tit for Tat, by exploiting the
// first. In the ecology it grows at first, while there are suckers to exploit, then dies out.
#[test]
fn the_round_robins_winner_can_die_out() {
    let field = [always_cooperate(), always_defect(), tit_for_tat()];
    let mut scores = [[0; MAX_SEATS]; MAX_SEATS];
    round_robin(&field, 200, 0, 0, &mut scores);
    let totals: Vec<u32> = (0..3).map(|i| total(&scores, 3, i)).collect();
    assert_eq!(totals, [1200, 1404, 1399]);

    let at = |generations| evolve(&scores, 3, generations);
    let equal = POPULATION / 3;
    assert_eq!(at(0)[..3], [equal; 3]);
    assert!(at(1)[1] > equal && at(2)[1] > at(1)[1]);
    assert!(at(10)[1] < at(2)[1]);
    let end = at(MAX_GENERATIONS);
    assert_eq!(end[1], 0);
    assert!(end[2] > end[0] && end[0] > 0);
}

// Tit for Tat answers a slip with a defection, and its twin answers that, and the echo goes on
// until another slip ends it. Pavlov recovers from a slip in two rounds. Without noise the two tie;
// with it, Pavlov takes over, in nearly every draw of the noise.
#[test]
fn noise_turns_tit_for_tats_echoes_against_it() {
    let field = [tit_for_tat(), pavlov()];
    let quiet = results_of(&field, 0, 0);
    assert_eq!(quiet.shares[0], quiet.shares[1]);

    let pavlov_wins = (0..100)
        .filter(|&seed| {
            let noisy = results_of(&field, 500, seed);
            noisy.shares[1] > noisy.shares[0]
        })
        .count();
    assert!(pavlov_wins >= 90, "{pavlov_wins}");
}

// Against its twin, a machine scores the mean of the twins' scores. Without noise they are equal.
#[test]
fn a_machine_plays_its_twin() {
    let field = [tit_for_tat(), pavlov()];
    let mut scores = [[0; MAX_SEATS]; MAX_SEATS];
    round_robin(&field, 200, 300, 99, &mut scores);
    let (a, b) = play(&pavlov(), &pavlov(), 200, 300, match_seed(99, 1, 1));
    assert_eq!(u32::from(scores[1][1]), (a + b) / 2);
    let (a, b) = play(&tit_for_tat(), &pavlov(), 200, 300, match_seed(99, 0, 1));
    assert_eq!((u32::from(scores[0][1]), u32::from(scores[1][0])), (a, b));
}

// The ecology shares out at most the population, and loses at most a unit a machine to rounding.
// A machine that dies out stays out.
#[test]
fn the_ecology_keeps_its_population() {
    let mut random = Random(0xec0);
    for round in 0..20 {
        let n = 1 + (random.next() % MAX_SEATS as u64) as usize;
        let field: Vec<Machine> = (0..n).map(|_| random.machine()).collect();
        let mut scores = [[0; MAX_SEATS]; MAX_SEATS];
        round_robin(&field, 100, (round % 2) * 200, random.next(), &mut scores);
        let mut before = evolve(&scores, n, 0);
        for generations in 1..30 {
            let after = evolve(&scores, n, generations);
            let sum: u32 = after.iter().sum();
            assert!(sum <= POPULATION && sum + n as u32 >= POPULATION);
            for i in 0..n {
                assert!(before[i] > 0 || after[i] == 0);
            }
            before = after;
        }
    }
}

#[test]
fn no_generations_leave_equal_shares() {
    let results = tournament(&[tit_for_tat(), always_defect()], 200, 0, 0, 0);
    assert_eq!(results.shares[..2], [POPULATION / 2; 2]);
}

/////////////////////// The split //////////////////////////////////////////////////////////////////

// The parts sum to the pool, each rounded down from its exact share, but the leader's, which takes
// what the rounding leaves: less than a unit a share. The pools up to 2^90 are checked against
// `pool * share / sum` in 128 bits; the largest, only for their sum, which cannot overflow.
#[test]
fn the_split_pays_out_the_pool_exactly() {
    let mut random = Random(0x5911);
    for pool in [0, 1, 7, 1_000_003, (1 << 90) - 1, i128::MAX / 3, i128::MAX] {
        for _ in 0..20 {
            let n = 1 + (random.next() % MAX_SEATS as u64) as usize;
            let mut shares = vec![0u32; n];
            let mut left = POPULATION;
            for share in shares.iter_mut() {
                *share = (random.next() % (u64::from(left) + 1)) as u32;
                left -= *share;
            }
            let Some(leader) = leader(&shares) else {
                assert_eq!(split(pool, &shares), [0; MAX_SEATS]);
                continue;
            };
            let parts = split(pool, &shares);
            assert_eq!(parts.iter().sum::<i128>(), pool);
            if pool >= 1 << 90 {
                continue;
            }
            let sum: i128 = shares.iter().map(|&share| i128::from(share)).sum();
            for (i, &share) in shares.iter().enumerate() {
                let exact = pool * i128::from(share) / sum;
                if i == leader {
                    assert!(parts[i] >= exact && parts[i] - exact < n as i128);
                } else {
                    assert_eq!(parts[i], exact);
                }
            }
        }
    }
}

#[test]
fn the_leader_is_the_largest_share_and_the_first_among_equals() {
    assert_eq!(leader(&[]), None);
    assert_eq!(leader(&[0, 0]), None);
    assert_eq!(leader(&[3, 5, 5, 1]), Some(1));
    assert_eq!(leader(&[0, 0, 2]), Some(2));
}
