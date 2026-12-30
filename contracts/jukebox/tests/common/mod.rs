#![allow(
    dead_code,
    reason = "each test file uses a different part of the fixture"
)]

pub use jukebox::{Config, JukeboxClient, Ledger, MAX_ARTISTS, Tally};
pub use thruput_erc20_if::ERC20Client;
pub use thruput_sdk::*;

/// When the first period starts, in seconds since the Unix epoch.
pub const START: u64 = 4_000_000_000;
pub const PERIOD: TimeSpan = TimeSpan::from_days(30);
pub const FEE: u64 = 1_000;
/// A month of 30-second songs, back to back.
pub const MAX_PLAYS: u32 = 86_400;
/// The fans in `click_farm`, and the accounts in its farm.
const FANS: u32 = 20;
const BOTS: u32 = 3;
/// What each fan in `click_farm` plays of each band, rotated: 600 songs a fan.
const PLAYS_PER_BAND: [u32; 4] = [300, 150, 100, 50];

pub fn who(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

/// `count` addresses, named `prefix0`, `prefix1`, and so on.
pub fn people(prefix: &str, count: u32) -> Vec<ContractAddress> {
    (0..count).map(|i| who(&format!("{prefix}{i}"))).collect()
}

/// A xorshift64 generator: the same numbers from the same seed, on every run.
pub fn xorshift(mut seed: u64) -> impl FnMut() -> u64 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    }
}

/// The start of period `period`, plus `seconds`.
pub fn time(period: u64, seconds: u64) -> TimePoint {
    let start = TimePoint::UNIX_EPOCH + TimeSpan::from_secs(START);
    start + TimeSpan::from_secs(PERIOD.as_secs() * period + seconds)
}

/// Registers the jukebox's code in an environment: as a native mock, or the RV32 artifact.
pub type ContractCode = fn(&TestEnvironmentHandle) -> ContractHash<JukeboxClient>;

#[derive(Clone, Copy)]
pub struct Setup {
    pub jukebox: Address<JukeboxClient>,
    pub token: Address<ERC20Client>,
}

pub struct Test {
    pub env: TestEnvironmentHandle,
    pub setup: Setup,
}

impl Test {
    /// A jukebox charging `FEE` a period, in the first second of period 0, on the code `code`
    /// registers in the environment.
    pub fn new(code: ContractCode) -> Self {
        Self::with_fee(code, FEE)
    }

    /// The same, charging `fee` a period instead.
    pub fn with_fee(code: ContractCode, fee: u64) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(time(0, 0));
        let token_code = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(&env));
        let jukebox_code = code(&env);
        let admin = who("admin");
        let r = env.transact(|tx| {
            tx.call(&admin).run(move || {
                let token = token_code.deploy(&DeployNonce::new([1; 32].into()));
                token.client().initialize(&admin);
                let jukebox = jukebox_code.deploy(&DeployNonce::new([2; 32].into()));
                jukebox.client().initialize(Config {
                    token,
                    fee,
                    origin: time(0, 0),
                    period: PERIOD,
                    max_plays: MAX_PLAYS,
                });
                (jukebox, token)
            })
        });
        r.assert_success();
        let (jukebox, token) = r.assert_return_as();
        let t = Self {
            env,
            setup: Setup { jukebox, token },
        };
        t.at(0, 1);
        t
    }

    /// Start a new block, `seconds` into period `period`.
    pub fn at(&self, period: u64, seconds: u64) {
        self.env.advance_block_at(time(period, seconds));
    }

    /// Run `f` as `caller`, in the open block.
    pub fn tx<R: xdr::WriteXDR>(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(Setup, JukeboxClient) -> R + std::panic::UnwindSafe,
    ) -> TransactResult {
        let s = self.setup;
        self.env
            .transact(|tx| tx.call(&caller).run(move || f(s, s.jukebox.client())))
    }

    /// Run `f` as `caller` and return what it returned. It must succeed.
    pub fn call<R: xdr::WriteXDR + xdr::ReadXDROwned>(
        &self,
        caller: ContractAddress,
        f: impl FnOnce(Setup, JukeboxClient) -> R + std::panic::UnwindSafe,
    ) -> R {
        let r = self.tx(caller, f);
        r.assert_success();
        r.assert_return_as()
    }

    /// Give each listener enough for `periods` fees, and let the jukebox take them. The grants
    /// are visible from the next block, which this starts at the same time.
    pub fn fund(&self, listeners: &[ContractAddress], periods: u64) {
        let amount =
            i128::from(self.call(who("admin"), |_, c| c.config().fee)) * i128::from(periods);
        for &listener in listeners {
            self.tx(who("admin"), move |s, _| {
                s.token.client().mint(&listener, amount);
            })
            .assert_success();
            self.tx(listener, move |s, _| {
                s.token.client().adjust_allowance(&s.jukebox, amount);
            })
            .assert_success();
        }
        self.env.advance_block();
    }

    pub fn subscribe(&self, listener: ContractAddress) -> TransactResult {
        self.tx(listener, |_, c| c.subscribe())
    }

    pub fn play(
        &self,
        listener: ContractAddress,
        artist: ContractAddress,
        count: u32,
    ) -> TransactResult {
        self.tx(listener, move |_, c| c.play(artist, count))
    }

    pub fn settle(&self, listener: ContractAddress) -> TransactResult {
        self.tx(who("settler"), move |_, c| c.settle(listener))
    }

    pub fn withdraw(&self, artist: ContractAddress) -> TransactResult {
        self.tx(artist, |_, c| c.withdraw())
    }

    pub fn tally(&self, period: u64, artist: ContractAddress) -> Tally {
        self.call(who("viewer"), move |_, c| c.tally(period, artist))
    }

    pub fn earnings(&self, artist: ContractAddress) -> u128 {
        self.call(who("viewer"), move |_, c| c.earnings(artist))
    }

    pub fn ledger(&self, listener: ContractAddress) -> Option<Ledger> {
        self.call(who("viewer"), move |_, c| c.ledger(listener))
    }

    pub fn balance(&self, owner: ContractAddress) -> i128 {
        self.call(who("viewer"), move |s, _| {
            s.token.client().get_balance_of(&owner)
        })
    }

    /// What the jukebox holds in its token.
    pub fn held(&self) -> i128 {
        self.balance(*self.setup.jukebox)
    }
}

/// `FANS` fans each pay a fee and play 600 songs by four bands, and a farm of `BOTS` accounts plays
/// its artist's songs as often as a period allows. Pooled, the farm would take 96% of every fee;
/// here, it gets its own fees back, and each fan's fee goes to the bands the fan played.
pub fn click_farm(code: ContractCode) {
    let t = Test::new(code);
    let fans = people("fan", FANS);
    let bots = people("bot", BOTS);
    let bands = people("band", 4);
    let farmer = who("farmer");
    t.fund(&fans, 1);
    t.fund(&bots, 1);
    for &listener in fans.iter().chain(&bots) {
        t.subscribe(listener).assert_success();
    }
    // A listener's plays go one a block, so every fan plays one band a block.
    for ((j, &band), second) in bands.iter().enumerate().zip(60..) {
        t.at(0, second);
        for (i, &fan) in fans.iter().enumerate() {
            let count = PLAYS_PER_BAND[(i + j) % PLAYS_PER_BAND.len()];
            t.play(fan, band, count).assert_success();
        }
    }
    for &bot in &bots {
        t.play(bot, farmer, MAX_PLAYS).assert_success();
    }
    t.at(1, 0);
    for &listener in fans.iter().chain(&bots) {
        t.settle(listener).assert_success();
    }
    t.at(1, 1);

    // What `accounts` fees add up to.
    let fees = |accounts: u32| u128::from(u64::from(accounts) * FEE);
    // 23 fees of 1,000, over 12,000 fans' plays and 259,200 of the farm's.
    let farm = t.tally(0, farmer);
    assert_eq!(farm.plays, u128::from(BOTS * MAX_PLAYS));
    assert_eq!(farm.paid, fees(BOTS));
    assert_eq!(farm.pro_rata, 21_982);
    assert_eq!(t.earnings(farmer), fees(BOTS));
    let bands: Vec<Tally> = bands.into_iter().map(|b| t.tally(0, b)).collect();
    assert_eq!(bands.iter().map(|b| b.paid).sum::<u128>(), fees(FANS));
    let per_band = fees(FANS) / u128::try_from(bands.len()).unwrap();
    for band in &bands {
        assert_eq!(band.plays, 3_000);
        // Each fan's fee is rounded by at most a unit a band.
        assert!(band.paid.abs_diff(per_band) <= u128::from(FANS), "{band:?}");
        assert_eq!(band.pro_rata, 254);
    }
    assert_eq!(t.held(), i128::try_from(fees(FANS + BOTS)).unwrap());
}

/// `count` listeners subscribe, and play the same artist, in one block; in the next period, they are
/// all settled in one block, beside the artist's withdrawal of an earlier listener's fee. Nothing
/// conflicts: the totals and the artist's earnings take only merging increases.
pub fn crowd(code: ContractCode, count: u32) {
    let t = Test::new(code);
    let crowd = people("listener", count);
    let star = who("star");
    let early = who("early");
    t.fund(&crowd, 1);
    t.fund(&[early], 1);
    t.subscribe(early).assert_success();
    t.at(0, 10);
    t.play(early, star, 1).assert_success();
    t.at(0, 20);

    for &listener in &crowd {
        t.subscribe(listener).assert_success();
    }
    t.at(0, 30);
    for &listener in &crowd {
        t.play(listener, star, 3).assert_success();
    }
    t.at(1, 0);
    t.settle(early).assert_success();
    t.at(1, 1);
    let r = t.withdraw(star);
    r.assert_success();
    assert_eq!(r.assert_return_as::<u128>(), u128::from(FEE));
    for &listener in &crowd {
        t.settle(listener).assert_success();
    }
    t.at(1, 2);

    let listeners = u64::from(count);
    assert_eq!(t.earnings(star), u128::from(listeners * FEE));
    let tally = t.tally(0, star);
    assert_eq!(tally.plays, u128::from(1 + 3 * listeners));
    assert_eq!(tally.paid, u128::from((listeners + 1) * FEE));
    assert_eq!(tally.pro_rata, tally.paid);
    assert_eq!(t.balance(star), i128::from(FEE));
    assert_eq!(t.held(), i128::from(listeners * FEE));
}
