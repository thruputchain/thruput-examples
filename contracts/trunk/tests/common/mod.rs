#![allow(
    dead_code,
    unused_imports,
    reason = "each test file uses a different part of the fixture"
)]

pub use thruput_erc20_if::ERC20Client;
pub use thruput_sdk::*;
pub use trunk::{MAX_SEGMENTS, Outcome, Segment, Terms, TrunkClient, TrunkError};

/// When the line is planned, in seconds since the Unix epoch.
pub const START: u64 = 4_000_000_000;
/// How long bidding stays open.
pub const BIDDING: TimeSpan = TimeSpan::from_days(30);
/// What each house on Mill Lane is given to bid with.
pub const LANE_FUNDS: u64 = 3_000;

pub fn who(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/// `count` addresses, named `prefix0`, `prefix1`, and so on.
pub fn people(prefix: &str, count: u32) -> Vec<ContractAddress> {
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

    /// An index into a slice of `len` items.
    pub fn index(&mut self, len: usize) -> usize {
        usize::try_from(self.below(u64::try_from(len).unwrap())).unwrap()
    }

    /// `items` in a random order.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.index(i + 1));
        }
    }

    /// True one time in `times`.
    pub fn one_in(&mut self, times: u64) -> bool {
        self.below(times) == 0
    }
}

/// `segment` as an index into a plan or an outcome's prices.
pub fn to_index(segment: u32) -> usize {
    usize::try_from(segment).unwrap()
}

/// `seconds` after the line is planned.
pub fn time(seconds: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(START + seconds)
}

/// A segment from `from` costing `cost`, with `house` at its end.
pub fn segment_from(from: Option<u32>, cost: u64, house: Option<ContractAddress>) -> Segment {
    Segment { from, cost, house }
}

/// Registers the line's code in an environment: as a native mock, or the RV32 artifact.
pub type ContractCode = fn(&TestEnvironmentHandle) -> ContractHash<TrunkClient>;

#[derive(Clone, Copy)]
pub struct Setup {
    pub trunk: Address<TrunkClient>,
    pub token: Address<ERC20Client>,
}

pub struct Test {
    pub env: TestEnvironmentHandle,
    pub setup: Setup,
}

impl Test {
    /// A line whose bidding closes `BIDDING` after it is planned, on the code `code` registers in
    /// the environment. Its plan is empty: the builder lays it out with `extend`.
    pub fn new(code: ContractCode) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(time(0));
        let token_code = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(&env));
        let trunk_code = code(&env);
        let admin = who("admin");
        let r = env.transact(|tx| {
            tx.call(&admin).run(move || {
                let token = token_code.deploy(&DeployNonce::new([1; 32].into()));
                token.client().initialize(&admin);
                let trunk = trunk_code.deploy(&DeployNonce::new([2; 32].into()));
                trunk.client().initialize(Terms {
                    token,
                    builder: who("builder"),
                    close: time(BIDDING.as_secs()),
                });
                (trunk, token)
            })
        });
        r.assert_success();
        let (trunk, token) = r.assert_return_as();
        let t = Self {
            env,
            setup: Setup { trunk, token },
        };
        t.at(1);
        t
    }

    /// The same, with `plan` laid out, one segment a block.
    pub fn with_plan(code: ContractCode, plan: &[Segment]) -> Self {
        let t = Self::new(code);
        for (&segment, second) in plan.iter().zip(2..) {
            t.extend(segment).assert_success();
            t.at(second);
        }
        t
    }

    /// Start a new block, `seconds` after the line was planned.
    pub fn at(&self, seconds: u64) {
        self.env.advance_block_at(time(seconds));
    }

    /// Start a new block in which bidding has closed.
    pub fn close(&self) {
        self.at(BIDDING.as_secs());
    }

    /// Run `f` as `caller`, in the open block.
    pub fn tx<R: xdr::WriteXDR>(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(Setup, TrunkClient) -> R + std::panic::UnwindSafe,
    ) -> TransactResult {
        let s = self.setup;
        self.env
            .transact(|tx| tx.call(&caller).run(move || f(s, s.trunk.client())))
    }

    /// Run `f` as `caller` and return what it returned. It must succeed.
    pub fn call<R: xdr::WriteXDR + xdr::ReadXDROwned>(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(Setup, TrunkClient) -> R + std::panic::UnwindSafe,
    ) -> R {
        let r = self.tx(caller, f);
        r.assert_success();
        r.assert_return_as()
    }

    /// Give each house `amount`, and let the line take it. The grants are visible from the next
    /// block, which this starts at the same time.
    pub fn fund(&self, houses: &[ContractAddress], amount: u64) {
        let amount = i128::from(amount);
        for &house in houses {
            self.tx(who("admin"), move |s, _| {
                s.token.client().mint(&house, amount);
            })
            .assert_success();
            self.tx(house, move |s, _| {
                s.token.client().adjust_allowance(&s.trunk, amount);
            })
            .assert_success();
        }
        self.env.advance_block();
    }

    pub fn extend(&self, segment: Segment) -> TransactResult {
        self.tx(who("builder"), move |_, c| c.extend(segment))
    }

    pub fn bid(&self, house: ContractAddress, segment: u32, amount: u64) -> TransactResult {
        self.tx(house, move |_, c| c.bid(segment, amount))
    }

    pub fn settle(&self) -> TransactResult {
        self.tx(who("settler"), |_, c| c.settle())
    }

    pub fn claim(&self, segment: u32) -> TransactResult {
        self.tx(who("claimer"), move |_, c| c.claim(segment))
    }

    pub fn quote(&self, segment: u32) -> u64 {
        self.call(who("viewer"), move |_, c| c.quote(segment))
    }

    pub fn preview(&self) -> Outcome {
        self.call(who("viewer"), |_, c| c.preview())
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.call(who("viewer"), |_, c| c.outcome())
    }

    pub fn bid_of(&self, segment: u32) -> u64 {
        self.call(who("viewer"), move |_, c| c.bid_of(segment))
    }

    pub fn balance(&self, owner: ContractAddress) -> i128 {
        self.call(who("viewer"), move |s, _| {
            s.token.client().get_balance_of(&owner)
        })
    }

    /// What the line holds in its token: every bid not yet claimed.
    pub fn held(&self) -> i128 {
        self.balance(*self.setup.trunk)
    }
}

/// The houses on Mill Lane.
pub struct MillLane {
    pub ana: ContractAddress,
    pub ben: ContractAddress,
    pub cal: ContractAddress,
    pub dee: ContractAddress,
}

/// The segment Ana's house is at, in [`MillLane::plan`].
pub const ANA_SEGMENT: u32 = 1;
/// The segment Ben's house is at.
pub const BEN_SEGMENT: u32 = 2;
/// The segment Cal's house is at.
pub const CAL_SEGMENT: u32 = 4;
/// The segment Dee's house is at.
pub const DEE_SEGMENT: u32 = 5;
/// What a connection is worth to Ana.
pub const ANA_VALUE: u64 = 800;
/// What a connection is worth to Ben.
pub const BEN_VALUE: u64 = 750;
/// What a connection is worth to Cal.
pub const CAL_VALUE: u64 = 1_200;
/// What a connection is worth to Dee.
pub const DEE_VALUE: u64 = 1_000;

impl MillLane {
    pub fn new() -> Self {
        Self {
            ana: who("ana"),
            ben: who("ben"),
            cal: who("cal"),
            dee: who("dee"),
        }
    }

    /// A line under the lane to a junction, a drop to Ana and to Ben there, and on to a bend, with
    /// a drop to Cal and Dee's long driveway:
    ///
    /// ```text
    /// source --0: 1,200-- junction --1: 300-- Ana
    ///                        |------2: 300-- Ben
    ///                        '------3: 600-- bend --4: 200-- Cal
    ///                                          '----5: 2,000-- Dee
    /// ```
    pub fn plan(&self) -> [Segment; 6] {
        [
            segment_from(None, 1_200, None),
            segment_from(Some(0), 300, Some(self.ana)),
            segment_from(Some(0), 300, Some(self.ben)),
            segment_from(Some(0), 600, None),
            segment_from(Some(3), 200, Some(self.cal)),
            segment_from(Some(3), 2_000, Some(self.dee)),
        ]
    }

    /// Each house with its segment and the bid it makes, given its own bid.
    pub fn bids(&self, ana: u64, ben: u64, cal: u64, dee: u64) -> [(ContractAddress, u32, u64); 4] {
        [
            (self.ana, ANA_SEGMENT, ana),
            (self.ben, BEN_SEGMENT, ben),
            (self.cal, CAL_SEGMENT, cal),
            (self.dee, DEE_SEGMENT, dee),
        ]
    }
}

/// The lane plans its line, and every house bids what a connection is worth. The line reaches
/// Ana, Ben and Cal; Dee's driveway is too long for her bid, and she gets it back. The builder is
/// paid exactly the 2,600 the built segments cost.
pub fn mill_lane(code: ContractCode) {
    let lane = MillLane::new();
    let t = Test::with_plan(code, &lane.plan());
    let houses = [lane.ana, lane.ben, lane.cal, lane.dee];
    t.fund(&houses, LANE_FUNDS);

    // Alone, Ana would pay for the trunk under the lane and her own drop.
    assert_eq!(t.quote(ANA_SEGMENT), 1_500);
    t.bid(lane.ana, ANA_SEGMENT, ANA_VALUE).assert_success();
    t.bid(lane.ben, BEN_SEGMENT, BEN_VALUE).assert_success();
    t.at(100);
    // With Ben, the lane's 1,200 is split two ways.
    assert_eq!(t.quote(ANA_SEGMENT), 900);
    t.bid(lane.cal, CAL_SEGMENT, CAL_VALUE).assert_success();
    t.bid(lane.dee, DEE_SEGMENT, DEE_VALUE).assert_success();
    t.at(200);
    // With everyone, four ways; but Dee cannot pay for her driveway.
    assert_eq!(t.quote(ANA_SEGMENT), 600);
    assert_eq!(t.quote(DEE_SEGMENT), 2_600);

    t.close();
    let outcome = t.call(who("settler"), |_, c| c.settle());
    assert_eq!(outcome, t.preview());
    let prices = &outcome.prices.0;
    assert_eq!(prices[to_index(ANA_SEGMENT)], Some(700));
    assert_eq!(prices[to_index(BEN_SEGMENT)], Some(700));
    assert_eq!(prices[to_index(CAL_SEGMENT)], Some(1_200));
    assert_eq!(prices[to_index(DEE_SEGMENT)], None);
    assert_eq!((outcome.cost, outcome.revenue), (2_600, 2_600));

    t.at(BIDDING.as_secs() + 1);
    for segment in [ANA_SEGMENT, BEN_SEGMENT, CAL_SEGMENT, DEE_SEGMENT] {
        t.claim(segment).assert_success();
    }
    t.at(BIDDING.as_secs() + 2);
    assert_eq!(t.balance(who("builder")), 2_600);
    let funds = i128::from(LANE_FUNDS);
    assert_eq!(t.balance(lane.ana), funds - 700);
    assert_eq!(t.balance(lane.ben), funds - 700);
    assert_eq!(t.balance(lane.cal), funds - 1_200);
    assert_eq!(t.balance(lane.dee), funds);
    assert_eq!(t.held(), 0);
}

/// A street of `count` houses, each on its own drop off one shared segment, all bid in one block,
/// and all are claimed for in one block. Nothing conflicts: each bid is its own value, and the
/// escrow is the token's merging balance.
pub fn street(code: ContractCode, count: u32) {
    const BID: u64 = 1_000;
    let t = Test::new(code);
    let houses = people("house", count);
    let shared = u64::from(count) * 100;
    t.extend(segment_from(None, shared, None)).assert_success();
    for (&house, second) in houses.iter().zip(2..) {
        t.at(second);
        t.extend(segment_from(Some(0), 10, Some(house)))
            .assert_success();
    }
    t.fund(&houses, BID);

    for (&house, segment) in houses.iter().zip(1..) {
        t.bid(house, segment, BID).assert_success();
    }
    t.at(1_000);
    let bidders = i128::from(count);
    assert_eq!(t.held(), i128::from(BID) * bidders);

    t.close();
    let outcome = t.call(who("settler"), |_, c| c.settle());
    // Each pays a hundred for the shared segment, and ten for its drop.
    assert!(
        outcome.prices.0[1..]
            .iter()
            .all(|&price| price == Some(110))
    );
    assert_eq!(outcome.revenue, outcome.cost);

    t.at(BIDDING.as_secs() + 1);
    for segment in 1..=count {
        t.claim(segment).assert_success();
    }
    t.at(BIDDING.as_secs() + 2);
    assert_eq!(t.balance(who("builder")), 110 * bidders);
    let refund = i128::from(BID) - 110;
    assert!(houses.iter().all(|&house| t.balance(house) == refund));
    assert_eq!(t.held(), 0);
}
