//! A match on the mock executor, a reference deferred acceptance to check it against, and the
//! seals a client computes. Shared by the native and the RV32 tests.
#![allow(dead_code)]

use sha2::{Digest, Sha256};
use stable_match::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::xdr::ReadXDROwned;
use thruput_sdk::*;

/// When the match starts: later than the mock executor's first block. Blocks are a second apart
/// from then on, and sealing and opening last 100 seconds each.
pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn sealing_ends() -> TimePoint {
    start() + TimeSpan::from_secs(100)
}

pub fn opening_ends() -> TimePoint {
    start() + TimeSpan::from_secs(200)
}

pub fn organizer() -> ContractAddress {
    ContractAddress::named("organizer")
}

/// The schedule every test match starts on.
pub fn schedule() -> Schedule {
    Schedule {
        organizer: organizer(),
        sealing_ends: sealing_ends(),
        opening_ends: opening_ends(),
    }
}

/// The nonce every test match is deployed with.
pub fn nonce() -> DeployNonce {
    DeployNonce::new(sha256_static!("stable-match"))
}

pub fn applicant(index: usize) -> ContractAddress {
    ContractAddress::named(&format!("applicant {index}"))
}

pub fn program(index: usize) -> ContractAddress {
    ContractAddress::named(&format!("program {index}"))
}

/// Each participant's salt: anything they keep to themselves until they open.
pub fn salt(who: &ContractAddress) -> SHA256Hash {
    SHA256Hash::from(Sha256::digest([b"salt".as_slice(), who.as_ref()].concat()).0)
}

/// A seal as a client computes it, off chain: see [`choices_seal`].
pub fn client_seal(
    domain: &[u8],
    stable_match: &ContractAddress,
    participant: &ContractAddress,
    salt: &SHA256Hash,
    list: &[ContractAddress],
) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(stable_match.as_ref());
    hasher.update(participant.as_ref());
    hasher.update(**salt);
    for entry in list {
        hasher.update(entry.as_ref());
    }
    SHA256Hash::from(hasher.finalize().0)
}

/// A match to run: each program's positions, each applicant's choices (program indexes), and each
/// program's ranking (applicant indexes). A program with `None` for a ranking never opens one.
#[derive(Clone, Debug)]
pub struct Instance {
    pub positions: Vec<u32>,
    pub choices: Vec<Vec<usize>>,
    pub rankings: Vec<Option<Vec<usize>>>,
}

impl Instance {
    pub fn applicants(&self) -> usize {
        self.choices.len()
    }

    pub fn programs(&self) -> usize {
        self.positions.len()
    }

    /// Where `applicant` is in `program`'s ranking, if it ranks them.
    pub fn rank(&self, program: usize, applicant: usize) -> Option<usize> {
        self.rankings[program]
            .as_ref()?
            .iter()
            .position(|&x| x == applicant)
    }

    /// Where `program` is in `applicant`'s choices, if they chose it.
    pub fn choice(&self, applicant: usize, program: usize) -> Option<usize> {
        self.choices[applicant].iter().position(|&x| x == program)
    }

    /// Deferred acceptance, the textbook way: one free applicant at a time, until none is free.
    /// Returns each applicant's program.
    pub fn deferred_acceptance(&self) -> Vec<Option<usize>> {
        let mut next = vec![0; self.applicants()];
        let mut held: Vec<Vec<usize>> = vec![Vec::new(); self.programs()];
        let mut free: Vec<usize> = (0..self.applicants()).rev().collect();
        while let Some(applicant) = free.pop() {
            let Some(&program) = self.choices[applicant].get(next[applicant]) else {
                continue;
            };
            next[applicant] += 1;
            if self.rank(program, applicant).is_none() {
                free.push(applicant);
                continue;
            }
            held[program].push(applicant);
            if held[program].len() > self.positions[program] as usize {
                let (lowest, _) = held[program]
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, holder)| self.rank(program, **holder))
                    .unwrap();
                free.push(held[program].remove(lowest));
            }
        }
        let mut placed = vec![None; self.applicants()];
        for (program, seats) in held.iter().enumerate() {
            for &applicant in seats {
                placed[applicant] = Some(program);
            }
        }
        placed
    }

    /// The applicant and program that would both rather have each other than what `placed` gave
    /// them, if any: the match is stable when there are none.
    pub fn blocking_pair(&self, placed: &[Option<usize>]) -> Option<(usize, usize)> {
        for applicant in 0..self.applicants() {
            for program in 0..self.programs() {
                let Some(choice) = self.choice(applicant, program) else {
                    continue;
                };
                let Some(rank) = self.rank(program, applicant) else {
                    continue;
                };
                let applicant_wants = match placed[applicant] {
                    None => true,
                    Some(current) => choice < self.choice(applicant, current).unwrap(),
                };
                let holding: Vec<usize> = (0..self.applicants())
                    .filter(|&holder| placed[holder] == Some(program))
                    .collect();
                let program_wants = holding.len() < self.positions[program] as usize
                    || holding
                        .iter()
                        .any(|&holder| rank < self.rank(program, holder).unwrap());
                if applicant_wants && program_wants && placed[applicant] != Some(program) {
                    return Some((applicant, program));
                }
            }
        }
        None
    }

    /// A random instance, from `seed`: `programs` programs of 1 to 3 positions, `applicants`
    /// applicants who each choose up to `MAX_CHOICES` programs, and rankings of up to
    /// `MAX_RANKED` of the applicants who chose the program, and a few who did not.
    pub fn random(seed: u64, applicants: usize, programs: usize) -> Self {
        let mut rng = Rng(seed);
        let positions = (0..programs).map(|_| 1 + rng.below(3) as u32).collect();
        let choices: Vec<Vec<usize>> = (0..applicants)
            .map(|_| {
                let mut list: Vec<usize> = (0..programs).collect();
                rng.shuffle(&mut list);
                let len = 1 + rng.below(programs.min(MAX_CHOICES as usize) as u64) as usize;
                list.truncate(len);
                list
            })
            .collect();
        let rankings = (0..programs)
            .map(|p| {
                let mut list = Vec::new();
                for (a, chosen) in choices.iter().enumerate() {
                    let chose = chosen.contains(&p);
                    // Most who chose the program, and a few who did not.
                    if (chose && rng.below(6) != 0) || (!chose && rng.below(8) == 0) {
                        list.push(a);
                    }
                }
                rng.shuffle(&mut list);
                list.truncate(MAX_RANKED as usize);
                Some(list)
            })
            .collect();
        Self {
            positions,
            choices,
            rankings,
        }
    }
}

/// splitmix64: enough randomness to vary instances and crank orders, the same on every run.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

/// How a test cranks a running match, block by block.
#[derive(Clone, Copy, Debug)]
pub enum Cranking {
    /// Every program with mail, in one block, first to last.
    AllAtOnce,
    /// Every program with mail, in one block, last to first.
    AllAtOnceReversed,
    /// One program a block: a random one with mail.
    OneAtATime(u64),
    /// A random subset of the programs with mail, in a random order, each block.
    Random(u64),
}

pub struct Fixture {
    pub env: TestEnvironmentHandle,
    pub address: Address<StableMatchClient>,
    // The mock registration a native test runs the match on, kept alive with it.
    _mock: Option<MockContract>,
}

impl Fixture {
    /// A match on `code`, initialized by the organizer in the first block, at [`start`]. `mock`
    /// is the registration `code` comes from, in a native test.
    pub fn new(
        env: TestEnvironmentHandle,
        code: ContractHash<StableMatchClient>,
        mock: Option<MockContract>,
    ) -> Self {
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut address = Address::<StableMatchClient>::default();
        env.transact(|tx| {
            tx.call(&organizer()).run(AssertUnwindSafe(|| {
                address = code.deploy(&nonce());
                address.client().initialize(schedule());
            }))
        })
        .assert_success();
        env.advance_block();
        Self {
            env,
            address,
            _mock: mock,
        }
    }

    pub fn client(&self) -> StableMatchClient {
        self.address.client()
    }

    pub fn contract(&self) -> ContractAddress {
        self.address.into()
    }

    /// Run `f` as `who`, in its own transaction in the current block. The caller checks the
    /// result.
    pub fn transact<T: WriteXDR>(
        &self,
        who: &ContractAddress,
        f: impl FnOnce(StableMatchClient) -> T,
    ) -> TransactResult {
        let client = self.client();
        self.env
            .transact(|tx| tx.call(who).run(AssertUnwindSafe(|| f(client))))
    }

    /// Run `f` as `who`, require it to commit, and return what it returned.
    pub fn call<T: WriteXDR + ReadXDROwned>(
        &self,
        who: &ContractAddress,
        f: impl FnOnce(StableMatchClient) -> T,
    ) -> T {
        let result = self.transact(who, f);
        result.assert_success();
        result.assert_return_as()
    }

    /// Run `f` as `who`, and require it to throw `error`.
    #[track_caller]
    pub fn refuse<T: WriteXDR>(
        &self,
        who: &ContractAddress,
        error: MatchError,
        f: impl FnOnce(StableMatchClient) -> T,
    ) {
        assert_eq!(self.transact(who, f).assert_abort_as::<MatchError>(), error);
    }

    /// Read a view, as a bystander.
    pub fn view<T: WriteXDR + ReadXDROwned>(&self, f: impl FnOnce(StableMatchClient) -> T) -> T {
        self.call(&ContractAddress::named("bystander"), f)
    }

    pub fn choices_seal(&self, who: &ContractAddress, choices: &[ContractAddress]) -> SHA256Hash {
        client_seal(CHOICES_DOMAIN, &self.contract(), who, &salt(who), choices)
    }

    pub fn ranking_seal(&self, who: &ContractAddress, ranking: &[ContractAddress]) -> SHA256Hash {
        client_seal(RANKING_DOMAIN, &self.contract(), who, &salt(who), ranking)
    }

    /// Admit everyone in `instance` and seal their lists, then open them once sealing ends.
    /// Every step is one block: admissions share one, seals another, and openings a third.
    /// Leaves the match running.
    pub fn enter(&self, instance: &Instance) {
        self.admit(instance);
        self.seal(instance);
        self.env.advance_block_at(sealing_ends());
        self.open(instance);
        self.env.advance_block_at(opening_ends());
    }

    pub fn admit(&self, instance: &Instance) {
        for (j, &positions) in instance.positions.iter().enumerate() {
            self.call(&organizer(), |c| c.admit_program(program(j), positions));
        }
        for i in 0..instance.applicants() {
            self.call(&organizer(), |c| c.admit_applicant(applicant(i)));
        }
        self.env.advance_block();
    }

    pub fn seal(&self, instance: &Instance) {
        for (j, ranking) in instance.rankings.iter().enumerate() {
            if let Some(ranking) = ranking {
                let seal = self.ranking_seal(&program(j), &addresses(ranking, applicant));
                self.call(&program(j), |c| c.seal_ranking(seal));
            }
        }
        for (i, choices) in instance.choices.iter().enumerate() {
            let seal = self.choices_seal(&applicant(i), &addresses(choices, program));
            self.call(&applicant(i), |c| c.seal_choices(seal));
        }
        self.env.advance_block();
    }

    pub fn open(&self, instance: &Instance) {
        for (j, ranking) in instance.rankings.iter().enumerate() {
            if let Some(ranking) = ranking {
                let who = program(j);
                let ranking = VecM(addresses(ranking, applicant));
                self.call(&who, |c| c.open_ranking(ranking, salt(&who)));
            }
        }
        for (i, choices) in instance.choices.iter().enumerate() {
            let who = applicant(i);
            let choices = VecM(addresses(choices, program));
            self.call(&who, |c| c.open_choices(choices, salt(&who)));
        }
        self.env.advance_block();
    }

    /// Crank a running match, `cranking`'s way, until it settles. Returns how many blocks it took.
    pub fn settle(&self, instance: &Instance, cranking: Cranking) -> usize {
        let mut blocks = 0;
        while !self.view(|c| c.settled()) {
            let mut with_mail: Vec<usize> = (0..instance.programs())
                .filter(|&j| self.view(|c| c.has_mail(program(j))))
                .collect();
            let order = match cranking {
                Cranking::AllAtOnce => with_mail,
                Cranking::AllAtOnceReversed => with_mail.into_iter().rev().collect(),
                Cranking::OneAtATime(seed) => {
                    let mut rng = Rng(seed ^ blocks as u64);
                    vec![with_mail[rng.below(with_mail.len() as u64) as usize]]
                }
                Cranking::Random(seed) => {
                    let mut rng = Rng(seed ^ blocks as u64);
                    rng.shuffle(&mut with_mail);
                    let keep = 1 + rng.below(with_mail.len() as u64) as usize;
                    with_mail.truncate(keep);
                    with_mail
                }
            };
            for j in order {
                self.call(&ContractAddress::named("cranker"), |c| c.crank(program(j)));
            }
            self.env.advance_block();
            blocks += 1;
            assert!(blocks < 10_000, "the match did not settle");
        }
        blocks
    }

    /// Each applicant's program, read from the programs' seats.
    pub fn placed(&self, instance: &Instance) -> Vec<Option<usize>> {
        let mut placed = vec![None; instance.applicants()];
        for j in 0..instance.programs() {
            for seat in self.view(|c| c.seats(program(j))).0 {
                let i = (0..instance.applicants())
                    .find(|&i| applicant(i) == seat.applicant)
                    .expect("a seat holds an applicant in the match");
                assert_eq!(placed[i], None, "applicant {i} holds two seats");
                placed[i] = Some(j);
            }
        }
        placed
    }
}

/// `indexes` as addresses, by `name`.
pub fn addresses(indexes: &[usize], name: fn(usize) -> ContractAddress) -> Vec<ContractAddress> {
    indexes.iter().map(|&i| name(i)).collect()
}
