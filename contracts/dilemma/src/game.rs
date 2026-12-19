//! The game, apart from the chain: machines, matches, the round robin and the ecology.
//!
//! Nothing here reads storage or calls the runtime. A client runs the same code off chain, to try
//! a machine before entering it, or to check a tournament's result.

use thruput_sdk::*;

/// The states every machine has. A machine that needs fewer leaves the rest unreachable.
pub const STATES: usize = 16;

/// The most entries a tournament seats: room for Axelrod's second tournament, which had 63.
pub const MAX_SEATS: usize = 64;

/// The longest match a tournament may ask for. A match scores at most [`TEMPTATION`] a round, so
/// a score fits a `u16`.
pub const MAX_ROUNDS: u32 = 1_000;

/// The most generations of the ecology a tournament may ask for.
pub const MAX_GENERATIONS: u32 = 1_000;

// What a move scores, against what the other player played. These are Axelrod's.

/// What each of two cooperators scores.
pub const REWARD: u32 = 3;
/// What a cooperator scores against a defector.
pub const SUCKER: u32 = 0;
/// What a defector scores against a cooperator.
pub const TEMPTATION: u32 = 5;
/// What each of two defectors scores.
pub const PUNISHMENT: u32 = 1;

/// The noise a tournament gives is in basis points: the chance, out of this, that a move slips.
pub const NOISE_SCALE: u32 = 10_000;

/// The population the ecology shares among the machines. Each share fits a `u32`, which the
/// guest multiplies in two instructions.
pub const POPULATION: u32 = 1 << 31;

/// A move: cooperate.
pub const COOPERATE: u8 = 0;

/// A move: defect.
pub const DEFECT: u8 = 1;

/// A strategy: a machine with [`STATES`] states that starts in state 0.
///
/// Each round, it plays the move its state gives, then moves to the state its table gives for the
/// move the other player made. Tit for Tat is two states: state 0 cooperates and state 1 defects,
/// and both go to state 0 after a cooperation and to state 1 after a defection.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Machine {
    /// The move in state `s`: [`COOPERATE`] or [`DEFECT`].
    pub moves: [u8; STATES],
    /// The state after state `s`, when the other player cooperated.
    pub on_cooperate: [u8; STATES],
    /// The state after state `s`, when the other player defected.
    pub on_defect: [u8; STATES],
}

/// The bytes of a machine, as a commitment covers them: `moves`, `on_cooperate`, then
/// `on_defect`.
pub const MACHINE_BYTES: usize = 3 * STATES;

impl Machine {
    /// Whether every move is a move, and every transition names a state.
    pub fn is_valid(&self) -> bool {
        self.moves.iter().all(|&play| play <= DEFECT)
            && self
                .on_cooperate
                .iter()
                .chain(&self.on_defect)
                .all(|&state| usize::from(state) < STATES)
    }

    pub fn to_bytes(&self) -> [u8; MACHINE_BYTES] {
        let mut bytes = [0; MACHINE_BYTES];
        bytes[..STATES].copy_from_slice(&self.moves);
        bytes[STATES..2 * STATES].copy_from_slice(&self.on_cooperate);
        bytes[2 * STATES..].copy_from_slice(&self.on_defect);
        bytes
    }

    // Only a valid machine is played, so `state` is always below `STATES`. Taking it modulo
    // `STATES`, a power of two, costs one instruction and spares a bounds check.
    fn defects_in(&self, state: u8) -> bool {
        self.moves[usize::from(state) % STATES] == DEFECT
    }

    fn after(&self, state: u8, other_defected: bool) -> u8 {
        let table = if other_defected {
            &self.on_defect
        } else {
            &self.on_cooperate
        };
        table[usize::from(state) % STATES]
    }
}

/// What a player scores in a round: `mine_defects` is whether it defected, and `theirs_defects`
/// whether the other player did.
pub fn payoff(mine_defects: bool, theirs_defects: bool) -> u32 {
    match (mine_defects, theirs_defects) {
        (false, false) => REWARD,
        (false, true) => SUCKER,
        (true, false) => TEMPTATION,
        (true, true) => PUNISHMENT,
    }
}

// SplitMix64's output function: a cheap, well-mixed function of a 64-bit counter.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Where a match's moves slip: SplitMix64, from the match's seed. Every validator, and every
/// client, draws the same slips.
struct Slips {
    state: u64,
    // A draw of 32 bits slips if it is below this: `noise / NOISE_SCALE` of all of them.
    threshold: u64,
}

impl Slips {
    fn new(seed: u64, noise: u32) -> Self {
        Self {
            state: seed,
            threshold: (u64::from(noise) << 32) / u64::from(NOISE_SCALE),
        }
    }

    // Whether each player's move slips this round: one draw, 32 bits for each.
    fn draw(&mut self) -> (bool, bool) {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let bits = mix(self.state);
        (
            (bits & 0xffff_ffff) < self.threshold,
            (bits >> 32) < self.threshold,
        )
    }
}

/// What `a` and `b` score, in that order, in a match of `rounds` rounds.
///
/// With `noise` above zero, each move slips to the other move with probability
/// `noise / NOISE_SCALE`, drawn from `seed`. A machine does not know its own move slipped: both
/// players see the moves as made.
pub fn play(a: &Machine, b: &Machine, rounds: u32, noise: u32, seed: u64) -> (u32, u32) {
    let mut slips = Slips::new(seed, noise);
    let (mut state_a, mut state_b) = (0, 0);
    let (mut score_a, mut score_b) = (0, 0);
    for _ in 0..rounds {
        let (mut move_a, mut move_b) = (a.defects_in(state_a), b.defects_in(state_b));
        if noise > 0 {
            let (slip_a, slip_b) = slips.draw();
            move_a ^= slip_a;
            move_b ^= slip_b;
        }
        score_a += payoff(move_a, move_b);
        score_b += payoff(move_b, move_a);
        state_a = a.after(state_a, move_b);
        state_b = b.after(state_b, move_a);
    }
    (score_a, score_b)
}

/// The seed of the match between machines `i` and `j`, `i <= j`, of a tournament seeded `seed`.
pub fn match_seed(seed: u64, i: usize, j: usize) -> u64 {
    mix(seed ^ ((i as u64) << 32) ^ (j as u64))
}

/// What each machine scored against each: `scores[i][j]` is what machine `i` scored in its match
/// against machine `j`.
pub type Scores = [[u16; MAX_SEATS]; MAX_SEATS];

/// Play each pair of `machines` a match, and each machine one against its twin, as Axelrod did.
/// Against its twin, a machine scores the mean of the two twins' scores, rounded down. Without
/// noise, both twins score the same.
///
/// At most [`MAX_SEATS`] machines, each valid, and at most [`MAX_ROUNDS`] rounds. Writes the
/// scores into `scores`, which a contract keeps once, since it is an eighth of the guest's stack.
pub fn round_robin(machines: &[Machine], rounds: u32, noise: u32, seed: u64, scores: &mut Scores) {
    for (i, a) in machines.iter().enumerate() {
        for (j, b) in machines.iter().enumerate().skip(i) {
            let (score_a, score_b) = play(a, b, rounds, noise, match_seed(seed, i, j));
            // A score is at most `TEMPTATION * MAX_ROUNDS`, which fits.
            if i == j {
                scores[i][i] = ((score_a + score_b) / 2) as u16;
            } else {
                scores[i][j] = score_a as u16;
                scores[j][i] = score_b as u16;
            }
        }
    }
}

/// Machine `i`'s total over its matches against the first `n` machines, its twin among them: how
/// Axelrod ranked his tournaments.
pub fn total(scores: &Scores, n: usize, i: usize) -> u32 {
    scores[i][..n].iter().map(|&score| u32::from(score)).sum()
}

/// The ecology: how the population of each of the first `n` machines grows, from equal shares of
/// [`POPULATION`], over `generations` generations.
///
/// Each generation, a machine's fitness is what it scores against the population: the sum of its
/// scores against each machine, weighted by that machine's population. Each machine's next
/// population is its share of [`POPULATION`] in proportion to its population times its fitness.
/// This is the discrete replicator dynamics of Axelrod's ecological tournament. A share rounds
/// down, so the shares sum to at most [`POPULATION`], and a machine whose share rounds to zero is
/// extinct, for good.
///
/// Stops early once a generation changes nothing.
pub fn evolve(scores: &Scores, n: usize, generations: u32) -> [u32; MAX_SEATS] {
    let mut population = [0; MAX_SEATS];
    if n == 0 {
        return population;
    }
    population[..n].fill(POPULATION / n as u32);

    for _ in 0..generations {
        // A fitness is at most `TEMPTATION * MAX_ROUNDS * POPULATION`, under 2^44.
        let mut fitness = [0u64; MAX_SEATS];
        // The population's total fitness: at most `POPULATION` times the largest, under 2^75.
        let mut sum = 0u128;
        for i in 0..n {
            if population[i] == 0 {
                continue;
            }
            fitness[i] = scores[i][..n]
                .iter()
                .zip(&population[..n])
                .map(|(&score, &others)| u64::from(score) * u64::from(others))
                .sum();
            sum += u128::from(population[i]) * u128::from(fitness[i]);
        }
        if sum == 0 {
            break;
        }
        let mut changed = false;
        for i in 0..n {
            // At most 2^31 * 2^31 * 2^44 before the division, and at most `POPULATION` after.
            let next = (u128::from(POPULATION) * u128::from(population[i]) * u128::from(fitness[i])
                / sum) as u32;
            changed |= next != population[i];
            population[i] = next;
        }
        if !changed {
            break;
        }
    }
    population
}

/// What a tournament comes to, for each machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Results {
    /// Each machine's [`total`].
    pub totals: [u32; MAX_SEATS],
    /// Each machine's population after the ecology: see [`evolve`].
    pub shares: [u32; MAX_SEATS],
}

/// Play the [`round_robin`], then run the ecology over its scores.
///
/// Never inlined: the scores are an eighth of the guest's stack, and live only in this call, so a
/// caller can read and write storage before and after it without holding them.
#[inline(never)]
pub fn tournament(
    machines: &[Machine],
    rounds: u32,
    noise: u32,
    seed: u64,
    generations: u32,
) -> Results {
    let n = machines.len();
    let mut scores = [[0; MAX_SEATS]; MAX_SEATS];
    round_robin(machines, rounds, noise, seed, &mut scores);
    let mut totals = [0; MAX_SEATS];
    for (i, total_of_i) in totals.iter_mut().enumerate().take(n) {
        *total_of_i = total(&scores, n, i);
    }
    Results {
        totals,
        shares: evolve(&scores, n, generations),
    }
}

/// The index of the largest of `shares`, the lowest among equals, if any is above zero.
pub fn leader(shares: &[u32]) -> Option<usize> {
    let mut leader = None;
    for (i, &share) in shares.iter().enumerate() {
        if share > 0 && leader.is_none_or(|best: usize| share > shares[best]) {
            leader = Some(i);
        }
    }
    leader
}

/// Split `pool`, which is not negative, in proportion to `shares`, rounding each part down. What
/// the rounding leaves goes to the [`leader`], so the parts sum to `pool`. All zero if no share is
/// above zero.
///
/// The shares sum to at most 2^31, as the ecology's do.
pub fn split(pool: i128, shares: &[u32]) -> [i128; MAX_SEATS] {
    let mut parts = [0; MAX_SEATS];
    let Some(leader) = leader(shares) else {
        return parts;
    };
    let sum: i128 = shares.iter().map(|&share| i128::from(share)).sum();
    // `pool * share / sum`, without the product: the remainder is below `sum`, so the remainder
    // times a share is below 2^64.
    let (quotient, remainder) = (pool / sum, pool % sum);
    for (part, &share) in parts.iter_mut().zip(shares) {
        let share = i128::from(share);
        *part = quotient * share + remainder * share / sum;
    }
    parts[leader] += pool - parts.iter().sum::<i128>();
    parts
}
