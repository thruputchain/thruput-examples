#![allow(
    dead_code,
    unused_imports,
    reason = "each test file uses a different part of the fixture"
)]

pub use relay::delegation::{Elector, count_votes, resolve};
pub use relay::{
    Delegates, Enrollee, MAX_ENROLL, MAX_MEMBERS, MAX_OPTIONS, MAX_RANKS, MIN_OPTIONS, Member,
    Motion, Outcome, RelayClient, RelayError, Route, Seat, Subject, Terms,
};
pub use thruput_erc20_if::ERC20Client;
pub use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
pub use thruput_sdk::*;

/// When the assembly starts, in seconds since the Unix epoch.
pub const START: u64 = 4_000_000_000;
/// The least time between tabling a motion and its freeze.
pub const NOTICE: TimeSpan = TimeSpan::from_days(3);
/// The least time between a motion's freeze and its close.
pub const QUIET: TimeSpan = TimeSpan::from_days(1);

/// Option 0 of a yes-or-no motion.
pub const YES: u32 = 0;
/// Option 1 of a yes-or-no motion.
pub const NO: u32 = 1;

pub fn who(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/// `count` addresses, named `prefix0`, `prefix1`, and so on.
pub fn named(prefix: &str, count: u32) -> Vec<ContractAddress> {
    (0..count).map(|i| who(&format!("{prefix}{i}"))).collect()
}

/// A xorshift64 generator: the same numbers from the same seed, on every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// A number in `0..bound`.
    pub fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }

    /// A seat among `members`.
    pub fn seat(&mut self, members: u32) -> Seat {
        Seat::try_from(self.below(u64::from(members))).unwrap()
    }

    /// True one time in `times`.
    pub fn one_in(&mut self, times: u64) -> bool {
        self.below(times) == 0
    }
}

/// `seconds` after the assembly starts.
pub fn time(seconds: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(START + seconds)
}

/// `delegates` as a ranking to pass to `delegate`.
pub fn ranking(delegates: &[Seat]) -> Delegates {
    delegates.try_into().unwrap()
}

/// A motion's subject.
pub fn subject(text: &str) -> Subject {
    text.try_into().unwrap()
}

/// Registers the assembly's code in an environment: as a native mock, or the RV32 artifact.
pub type ContractCode = fn(&TestEnvironmentHandle) -> ContractHash<RelayClient>;

/// An assembly, in a test environment, and the time of the block the test is in.
pub struct Test {
    pub env: TestEnvironmentHandle,
    pub relay: Address<RelayClient>,
    now: std::cell::Cell<u64>,
}

impl Test {
    /// An assembly chaired by `who("chair")`, on the code `code` registers, with storage free.
    /// Returns in the block after it started.
    pub fn new(code: ContractCode) -> Self {
        Self::start(TestEnvironment::no_cost(), code, 0)
    }

    /// The same, in `env`, with the chair sending the assembly `funds` native tokens to pay for
    /// its storage.
    pub fn start(env: TestEnvironmentHandle, code: ContractCode, funds: i128) -> Self {
        env.advance_block_at(time(0));
        let relay_code = code(&env);
        let chair = who("chair");
        let r = env.transact(|tx| {
            tx.call(&chair).run(move || {
                // Deploy and start the assembly in one transaction, so nobody can start it first.
                let relay = relay_code.deploy(&DeployNonce::new([1; 32].into()));
                if funds > 0 {
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&relay, funds);
                }
                relay.client().initialize(Terms {
                    chair,
                    notice: NOTICE,
                    quiet: QUIET,
                });
                relay
            })
        });
        r.assert_success();
        let relay = r.assert_return_as();
        let t = Self {
            env,
            relay,
            now: std::cell::Cell::new(0),
        };
        t.next_block();
        t
    }

    /// Start a new block, `seconds` after the assembly started.
    pub fn at(&self, seconds: u64) {
        self.now.set(seconds);
        self.env.advance_block_at(time(seconds));
    }

    /// Start a new block, a second after the last.
    pub fn next_block(&self) {
        self.at(self.now.get() + 1);
    }

    /// How many seconds after the assembly started the current block is.
    pub fn now(&self) -> u64 {
        self.now.get()
    }

    /// Run `f` as `caller`, in the open block.
    pub fn tx<R: xdr::WriteXDR>(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(RelayClient) -> R + std::panic::UnwindSafe,
    ) -> TransactResult {
        let relay = self.relay;
        self.env
            .transact(|tx| tx.call(&caller).run(move || f(relay.client())))
    }

    /// Run `f` as `caller` and return what it returned. It must succeed.
    pub fn call<R: xdr::WriteXDR + xdr::ReadXDROwned>(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(RelayClient) -> R + std::panic::UnwindSafe,
    ) -> R {
        let r = self.tx(caller, f);
        r.assert_success();
        r.assert_return_as()
    }

    /// Run `f` as `caller` in the open block, without committing it.
    pub fn uncommitted(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(RelayClient) + std::panic::UnwindSafe + 'static,
    ) -> MockTransactionHandler {
        let relay = self.relay;
        let mut tx = self.env.transaction().build();
        tx.call(&caller)
            .run(move || f(relay.client()))
            .assert_success();
        tx
    }

    /// Enroll `members` with their weights, as the chair, a batch a block. Returns each member's
    /// seat, in the block after the last batch.
    pub fn enroll(&self, members: &[(ContractAddress, u32)]) -> Vec<Seat> {
        let batch = usize::try_from(MAX_ENROLL).unwrap();
        let mut seats = Vec::new();
        for chunk in members.chunks(batch) {
            let enrollees: Vec<Enrollee> = chunk
                .iter()
                .map(|&(member, weight)| Enrollee { member, weight })
                .collect();
            let first = self.call(who("chair"), move |c| {
                c.enroll(enrollees.try_into().unwrap())
            });
            let added = u32::try_from(chunk.len()).unwrap();
            seats.extend(first..first + added);
            // Each batch adds to the roster's length, so batches go a block apiece.
            self.next_block();
        }
        seats
    }

    /// Table a motion with `options` options, frozen after the least notice and closed after the
    /// least quiet period, and start the next block. Returns it.
    pub fn table(&self, options: u32) -> Motion {
        let freeze = time(self.now()) + NOTICE;
        let close = freeze + QUIET;
        let id = self.call(who("chair"), move |c| {
            c.table(subject("Open on Sundays"), options, freeze, close)
        });
        self.next_block();
        let motion = self.motion().unwrap();
        assert_eq!(motion.id, id);
        motion
    }

    /// Start a block at the current motion's freeze.
    pub fn at_freeze(&self) {
        let motion = self.motion().unwrap();
        self.at(seconds(motion.freeze));
    }

    /// Start a block at the current motion's close.
    pub fn at_close(&self) {
        let motion = self.motion().unwrap();
        self.at(seconds(motion.close));
    }

    pub fn delegate(&self, member: ContractAddress, delegates: &[Seat]) -> TransactResult {
        let delegates = ranking(delegates);
        self.tx(member, move |c| c.delegate(delegates))
    }

    pub fn vote(&self, member: ContractAddress, option: u32) -> TransactResult {
        self.tx(member, move |c| c.vote(option))
    }

    pub fn retract(&self, member: ContractAddress) -> TransactResult {
        self.tx(member, |c| c.retract())
    }

    pub fn tally(&self) -> TransactResult {
        self.tx(who("teller"), |c| c.tally())
    }

    pub fn motion(&self) -> Option<Motion> {
        self.call(who("viewer"), |c| c.motion())
    }

    pub fn outcome(&self, id: u32) -> Option<Outcome> {
        self.call(who("viewer"), move |c| c.outcome(id))
    }

    pub fn preview(&self) -> Outcome {
        self.call(who("viewer"), |c| c.preview())
    }

    pub fn route(&self, seat: Seat) -> Route {
        self.call(who("viewer"), move |c| c.route(seat))
    }

    pub fn member(&self, seat: Seat) -> Member {
        self.call(who("viewer"), move |c| c.member(seat))
    }
}

/// `point` in seconds after the assembly started.
pub fn seconds(point: TimePoint) -> u64 {
    (point - time(0)).as_secs()
}

/// An outcome, spelled out: totals, unrepresented, winner, heaviest, longest.
pub fn expected_outcome(
    totals: &[u64],
    unrepresented: u64,
    winner: Option<u32>,
    heaviest: u64,
    longest: u32,
) -> Outcome {
    Outcome {
        totals: totals.try_into().unwrap(),
        unrepresented,
        winner,
        heaviest,
        longest,
    }
}

/// Require `result` to be refused with `error`.
pub fn refused(result: TransactResult, error: RelayError) {
    assert_eq!(result.assert_abort_as::<RelayError>(), error);
}

/// How a member acts, for building assemblies in tests.
#[derive(Clone, Debug)]
pub enum Act {
    Vote(u32),
    Delegate(Vec<Seat>),
}

/// The members of an assembly whose members act as `acts` say, each of weight one.
pub fn electors(acts: &[Act]) -> Vec<Elector> {
    acts.iter()
        .map(|act| match act {
            Act::Vote(option) => Elector::new(1, &[], Some(*option), None),
            Act::Delegate(delegates) => Elector::new(1, delegates, None, None),
        })
        .collect()
}

/// `count` members, each voting one time in `vote_one_in` for one of `options`, and otherwise
/// ranking up to `MAX_RANKS` others.
pub fn random_acts(rng: &mut Rng, count: u32, vote_one_in: u64, options: u32) -> Vec<Act> {
    (0..count)
        .map(|seat| {
            if rng.one_in(vote_one_in) {
                Act::Vote(u32::try_from(rng.below(u64::from(options))).unwrap())
            } else {
                Act::Delegate(random_delegates(rng, seat, count))
            }
        })
        .collect()
}

/// The bakery, a workers' co-op of seven, and the shares each holds.
pub struct Bakery {
    pub ana: ContractAddress,
    pub ben: ContractAddress,
    pub cal: ContractAddress,
    pub dee: ContractAddress,
    pub eve: ContractAddress,
    pub fay: ContractAddress,
    pub gus: ContractAddress,
}

pub const ANA: Seat = 0;
pub const BEN: Seat = 1;
pub const CAL: Seat = 2;
pub const DEE: Seat = 3;
pub const EVE: Seat = 4;
pub const FAY: Seat = 5;
pub const GUS: Seat = 6;

impl Bakery {
    pub fn new() -> Self {
        Self {
            ana: who("ana"),
            ben: who("ben"),
            cal: who("cal"),
            dee: who("dee"),
            eve: who("eve"),
            fay: who("fay"),
            gus: who("gus"),
        }
    }

    /// The members, in seat order, with their shares.
    pub fn members(&self) -> [(ContractAddress, u32); 7] {
        [
            (self.ana, 3),
            (self.ben, 2),
            (self.cal, 1),
            (self.dee, 2),
            (self.eve, 1),
            (self.fay, 1),
            (self.gus, 1),
        ]
    }

    /// Before the freeze: Cal votes yes and Eve no. Ana ranks Ben, who ranks Cal. Dee ranks Fay
    /// then Eve, and Fay ranks Dee. Gus ranks Ana then Eve.
    pub fn before_the_freeze(&self, t: &Test) {
        t.vote(self.cal, YES).assert_success();
        t.vote(self.eve, NO).assert_success();
        t.delegate(self.ana, &[BEN]).assert_success();
        t.delegate(self.ben, &[CAL]).assert_success();
        t.delegate(self.dee, &[FAY, EVE]).assert_success();
        t.delegate(self.fay, &[DEE]).assert_success();
        t.delegate(self.gus, &[ANA, EVE]).assert_success();
    }

    /// After the freeze: Cal changes its mind, and Fay votes yes itself.
    pub fn after_the_freeze(&self, t: &Test) {
        t.vote(self.cal, NO).assert_success();
        t.vote(self.fay, YES).assert_success();
    }
}

/// The README's bakery, checked route by route and at the tally.
pub fn bakery_scenario(code: ContractCode) {
    let bakery = Bakery::new();
    let t = Test::new(code);
    assert_eq!(
        t.enroll(&bakery.members()),
        [ANA, BEN, CAL, DEE, EVE, FAY, GUS]
    );
    let motion = t.table(2);
    bakery.before_the_freeze(&t);
    t.next_block();

    // Where each member's weight goes at the freeze.
    let routes = [
        (ANA, Some(BEN), Some(CAL), 2, Some(YES)),
        (BEN, Some(CAL), Some(CAL), 1, Some(YES)),
        (CAL, None, Some(CAL), 0, Some(YES)),
        (DEE, Some(EVE), Some(EVE), 1, Some(NO)),
        (EVE, None, Some(EVE), 0, Some(NO)),
        (FAY, Some(DEE), Some(EVE), 2, Some(NO)),
        (GUS, Some(EVE), Some(EVE), 1, Some(NO)),
    ];
    for (seat, next_hop, voter, hops, option) in routes {
        let route = Route {
            next_hop,
            voter,
            hops: Some(hops),
            option,
        };
        assert_eq!(t.route(seat), route, "seat {seat}");
    }
    assert_eq!(t.preview(), expected_outcome(&[6, 5], 0, Some(YES), 6, 2));

    t.at_freeze();
    bakery.after_the_freeze(&t);
    t.next_block();
    assert_eq!(t.route(ANA).option, Some(YES));
    assert_eq!(t.route(CAL).option, Some(NO));
    assert_eq!(t.route(FAY).option, Some(YES));

    t.at_close();
    let tallied = t.call(who("teller"), |c| c.tally());
    // Yes: Ana 3, Ben 2, Fay 1. No: Cal 1, Dee 2, Eve 1, Gus 1. Cal decided Ana's, Ben's and its
    // own shares, 6; Eve decided hers, Dee's and Gus's, 4.
    assert_eq!(tallied, expected_outcome(&[6, 5], 0, Some(YES), 6, 2));
    t.next_block();
    assert_eq!(t.outcome(motion.id), Some(tallied));
}

/// `count` members vote or delegate at random, all in one block, then tally. Nothing conflicts:
/// each writes only its own record.
pub fn crowd(code: ContractCode, count: u32) -> Outcome {
    let t = Test::new(code);
    let members = named("member", count);
    let weights: Vec<(ContractAddress, u32)> = members.iter().map(|&m| (m, 1)).collect();
    t.enroll(&weights);
    t.table(2);
    let acts = random_acts(&mut Rng::new(u64::from(count)), count, 4, 2);
    for (&member, act) in members.iter().zip(&acts) {
        match act {
            Act::Vote(option) => t.vote(member, *option),
            Act::Delegate(delegates) => t.delegate(member, delegates),
        }
        .assert_success();
    }
    t.at_close();
    let tallied = t.call(who("teller"), |c| c.tally());
    assert_eq!(tallied, count_votes(&electors(&acts), 2));
    tallied
}

/// Up to `MAX_RANKS` distinct delegates for `seat`, among `count` seats, none of them `seat`.
pub fn random_delegates(rng: &mut Rng, seat: Seat, count: u32) -> Vec<Seat> {
    let wanted = rng.below(u64::from(MAX_RANKS) + 1);
    let mut delegates = Vec::new();
    for _ in 0..wanted {
        let delegate = rng.seat(count);
        if delegate != seat && !delegates.contains(&delegate) {
            delegates.push(delegate);
        }
    }
    delegates
}
