use crate::colley::{MAX_ENTRIES, Ratings, TIE, Table};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::storage::{Array, Balance, Map, Value};
use thruput_sdk::*;

/// The most judges a contest has.
pub const MAX_JUDGES: u32 = 256;

/// The most verdicts a judge gives. With [`MAX_JUDGES`], a contest takes at most 65,536
/// verdicts: the [`MAX_HALF_POINTS`](crate::colley::MAX_HALF_POINTS) a table holds.
pub const MAX_VOTES_PER_JUDGE: u32 = 256;

/// The most places that win a share of the prize.
pub const MAX_PLACES: usize = 8;

/// Gas to give `close`: enough for the costliest close of the largest contest, about 150 million
/// in the RV32 guest. Reading the 2,016 cells of 64 entries takes 77 million; the solver, half a
/// million a step, a dozen steps on the tables the tests try and 128 at most; and paying 64 tied
/// entries, a few million. A typical close of 64 entries takes 84 million. See
/// `tests/test_rv32.rs`.
pub const CLOSE_GAS: u64 = 200_000_000;

/// Tags the hash a judge's matchups are drawn from.
pub const MATCHUP_DOMAIN: &[u8] = b"thruput-examples/versus/matchup";

// Where pair `{i, j}`'s cell is, for `i < j`: at `i * MAX_ENTRIES + j`. A cell holds both sides'
// half-points in one mergeable integer: what `i` took from `j` above bit 32, and what `j` took from
// `i` below it. Each side is at most `MAX_HALF_POINTS`, `2^17`, so neither carries into the other.
const CELLS: usize = MAX_ENTRIES * MAX_ENTRIES;
const SIDE_SHIFT: u32 = 32;

/// How a contest runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token the prize is in.
    pub currency: Address<ERC20Client>,

    /// The prize, taken from the organizer when the contest starts.
    pub prize: i128,

    /// How the prize splits between first place, second, and so on: place `k` gets
    /// `prize * weights[k] / sum(weights)`. Places past the last nonzero weight get nothing.
    pub weights: [u32; MAX_PLACES],

    /// The verdicts each judge gives, at most [`MAX_VOTES_PER_JUDGE`].
    pub votes_per_judge: u32,

    /// When judging ends.
    pub end: TimePoint,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Phase {
    /// The organizer is adding entries and judges.
    Setup = 0,
    /// The roster is sealed, and judges are judging.
    Open = 1,
    /// The prize is paid.
    Closed = 2,
    /// The organizer called it off before it opened, and took the prize back.
    Cancelled = 3,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Contest {
    pub organizer: ContractAddress,
    pub terms: Terms,
    pub phase: Phase,
    pub entries: u32,
    pub judges: u32,
    /// What judges' matchups are drawn from. Zero until the roster is sealed.
    pub seed: SHA256Hash,
}

/// Two entries, in the order a judge is shown them, for the judge's verdict number `step`.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Matchup {
    pub step: u32,
    pub first: u32,
    pub second: u32,
}

// `Debug` on every target, since the `Voted` event carries one.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    First = 0,
    Second = 1,
    Tie = 2,
}

/// Where the entries stand.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Standings {
    /// Each entry's Colley rating, in fixed point:
    /// [`RATING_ONE`](crate::colley::RATING_ONE) is a rating of 1. Entries past the contest's
    /// are zero.
    pub ratings: [i64; MAX_ENTRIES],
    /// The entries from first place down. Tied entries are listed in the order they were added.
    pub order: [u8; MAX_ENTRIES],
    /// Each entry's place, from 0 for first. Tied entries share the place of the first of them:
    /// two entries tie when their ratings are within [`TIE`], or when each is within it of the
    /// next between them.
    pub place: [u8; MAX_ENTRIES],
    /// The verdicts counted.
    pub verdicts: u32,
    /// The steps the solver took.
    pub steps: u32,
}

#[contract_exception]
pub enum VersusError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a contest can run on: see `initialize`.
    InvalidTerms = 3,
    NotOrganizer = 4,
    /// The contest is not in the phase this needs.
    WrongPhase = 5,
    TooManyEntries = 6,
    TooManyJudges = 7,
    AlreadyAJudge = 8,
    /// Sealing needs two entries and a judge.
    RosterTooSmall = 9,
    NotAJudge = 10,
    /// The judge has given every verdict they have.
    NoVotesLeft = 11,
    /// The matchup voted on is not the judge's next one: another pair, the pair shown the other
    /// way round, or a step the judge has already voted on.
    NotYourMatchup = 12,
    /// Judging has ended.
    Ended = 13,
    /// Judging has not ended yet.
    NotEnded = 14,
    NoSuchEntry = 15,
}

#[derive(Event, Clone, Debug)]
pub struct EntryAdded {
    #[topic]
    pub entry: u32,
    #[topic]
    pub payee: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct JudgeAdded {
    #[topic]
    pub judge: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Sealed {
    pub entries: u32,
    pub judges: u32,
    pub seed: SHA256Hash,
}

#[derive(Event, Clone, Debug)]
pub struct Voted {
    #[topic]
    pub judge: ContractAddress,
    pub step: u32,
    pub first: u32,
    pub second: u32,
    pub verdict: Verdict,
}

#[derive(Event, Clone, Debug)]
pub struct Paid {
    #[topic]
    pub entry: u32,
    #[topic]
    pub payee: ContractAddress,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Closed {
    pub verdicts: u32,
    pub first: u32,
}

/// A judge's matchup for verdict number `step`, in a contest of `entries` entries, at least 2,
/// with `seed`.
///
/// The SHA-256 of [`MATCHUP_DOMAIN`], the seed, the judge's address and the step (4 bytes,
/// big-endian) picks one of the `entries * (entries - 1) / 2` pairs, from its first 8 bytes, and
/// which of the two is shown first, from the low bit of the ninth. Every pair is as likely as any
/// other, to within `2^-52`, and either may be shown first: judges tend to favor one side, and
/// this spreads that over every entry alike.
pub fn matchup(seed: &SHA256Hash, judge: &ContractAddress, step: u32, entries: u32) -> Matchup {
    // The tag, then the seed (32 bytes), the judge (32) and the step (4).
    const TAG: usize = MATCHUP_DOMAIN.len();
    let mut bytes = [0u8; TAG + 32 + 32 + 4];
    bytes[..TAG].copy_from_slice(MATCHUP_DOMAIN);
    bytes[TAG..][..32].copy_from_slice(&**seed);
    bytes[TAG + 32..][..32].copy_from_slice(judge.as_ref());
    bytes[TAG + 64..].copy_from_slice(&step.to_be_bytes());
    let hash = sha256(&bytes);

    let n = u64::from(entries);
    let pairs = n * (n - 1) / 2;
    let mut rest = u64::from_be_bytes(hash[..8].try_into().unwrap()) % pairs;
    // Pairs are numbered row by row: (0, 1), (0, 2), ..., (0, n-1), (1, 2), ...
    let mut a = 0;
    let mut row = n - 1;
    while rest >= row {
        rest -= row;
        a += 1;
        row -= 1;
    }
    let b = a + 1 + rest;
    let (first, second) = if hash[8] & 1 == 0 { (a, b) } else { (b, a) };
    Matchup {
        step,
        first: first as u32,
        second: second as u32,
    }
}

/// The standings of a contest of `entries` entries, from their ratings.
///
/// Highest rating first. Runs of ratings each within [`TIE`] of the one before are tied: they
/// share a place, and are listed in the order the entries were added.
pub fn standings_from(ratings: &Ratings, entries: u32, verdicts: u32) -> Standings {
    let n = entries as usize;
    let rating = |entry: u8| i128::from(ratings.values[entry as usize]);

    // An insertion sort: 64 entries at most.
    let mut order: [u8; MAX_ENTRIES] = core::array::from_fn(|k| k as u8);
    for k in 1..n {
        let mut at = k;
        while at > 0 && rating(order[at - 1]) < rating(order[at]) {
            order.swap(at - 1, at);
            at -= 1;
        }
    }

    let mut place = [0u8; MAX_ENTRIES];
    let mut start = 0;
    while start < n {
        let mut end = start + 1;
        while end < n && rating(order[end - 1]) - rating(order[end]) <= i128::from(TIE) {
            end += 1;
        }
        // In entry order: an insertion sort, as above, which takes less code than `sort`.
        for k in start + 1..end {
            let mut at = k;
            while at > start && order[at - 1] > order[at] {
                order.swap(at - 1, at);
                at -= 1;
            }
        }
        for &entry in &order[start..end] {
            place[entry as usize] = start as u8;
        }
        start = end;
    }

    Standings {
        ratings: ratings.values,
        order,
        place,
        verdicts,
        steps: ratings.steps,
    }
}

/// Each entry's prize, by the standings of a contest of `entries` entries.
///
/// Place `k` is worth `prize * weights[k] / sum(weights)`, rounded down. Tied entries share what
/// the places they span are worth, equally, rounded down. What rounding leaves is not anybody's
/// prize: the contest returns it to the organizer.
pub fn prizes(terms: &Terms, entries: u32, standings: &Standings) -> [i128; MAX_ENTRIES] {
    let total = terms.weights.iter().map(|&w| i128::from(w)).sum::<i128>();
    let worth = |place: usize| {
        terms
            .weights
            .get(place)
            .map_or(0, |&w| mul_div_i128(terms.prize, i128::from(w), total))
    };
    // The place shared by the entry at position `at` from the top.
    let place_at = |at: usize| standings.place[standings.order[at] as usize] as usize;

    let mut per_entry = [0; MAX_ENTRIES];
    let n = entries as usize;
    let mut start = 0;
    while start < n {
        let mut end = start + 1;
        while end < n && place_at(end) == start {
            end += 1;
        }
        let each = (start..end).map(worth).sum::<i128>() / (end - start) as i128;
        for &entry in &standings.order[start..end] {
            per_entry[entry as usize] = each;
        }
        start = end;
    }
    per_entry
}

// Pair `{a, b}`'s cell.
fn cell(a: u32, b: u32) -> u32 {
    a.min(b) * MAX_ENTRIES as u32 + a.max(b)
}

// What giving `winner` `half_points` from `other` adds to their pair's cell.
fn packed_side(winner: u32, other: u32, half_points: i128) -> i128 {
    if winner < other {
        half_points << SIDE_SHIFT
    } else {
        half_points
    }
}

// A cell's two sides: what the lower entry took from the higher, and the higher from the lower.
fn unpack_sides(value: i128) -> (u32, u32) {
    ((value >> SIDE_SHIFT) as u32, value as u32)
}

/// A contest judged two entries at a time, by judges who do not choose which two, and ranked by
/// Colley's method. The prize goes by the ranking.
///
/// The organizer starts a contest with a prize, adds entries and judges, and seals the roster.
/// From then until the end, each judge is shown one pair at a time, drawn for them, and says which
/// is better, or that they tie. A verdict adds half-points to the cell for its pair; additions
/// merge, so every judge can vote in the same block. After the end, anyone closes the contest. The
/// close solves for the Colley ratings of the whole table, ranks the entries, and pays each place
/// its share of the prize. Tied entries share the places they span equally.
#[thruput_sdk::storage]
pub struct Versus {
    contest: Value<Contest>,
    // Each entry's payee.
    entries: Array<Value<ContractAddress>, MAX_ENTRIES>,
    // Each judge's verdicts so far. A judge is on the roster if they have an entry here.
    judges: Map<ContractAddress, Value<u32>>,
    // Half-points each pair of entries took from each other, both sides in one cell: see `cell`.
    // A verdict only adds, and additions merge, so any number of verdicts land in one block. One
    // cell a pair, not one a side, halves what the close reads.
    points: Array<Balance, CELLS>,
    standings: Value<Standings>,
}

impl Versus {
    fn load(&self) -> Contest {
        self.contest
            .try_get()
            .none_if_missing()
            .or_throw(VersusError::NotInitialized)
    }

    // The contest, for its organizer, in `phase`.
    fn organizing(&self, phase: Phase) -> Contest {
        let contest = self.load();
        ensure(contest.organizer == get_caller(), VersusError::NotOrganizer);
        ensure(contest.phase == phase, VersusError::WrongPhase);
        contest
    }

    fn is_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        let total: u64 = terms.weights.iter().map(|&w| u64::from(w)).sum();
        currency != ContractAddress::default()
            && currency != get_current_address()
            && terms.prize > 0
            && total > 0
            && (1..=MAX_VOTES_PER_JUDGE).contains(&terms.votes_per_judge)
            && terms.end > get_block_timepoint()
    }

    // The table of verdicts so far. Reads one cell for each pair of entries: nearly all of what
    // the close costs.
    fn table(&self, entries: u32) -> Table {
        let mut table = Table::new(entries as usize);
        for i in 0..entries {
            for j in i + 1..entries {
                let (i_took, j_took) = unpack_sides(self.points.at(cell(i, j)).get());
                if i_took > 0 {
                    table.add(i as usize, j as usize, i_took);
                }
                if j_took > 0 {
                    table.add(j as usize, i as usize, j_took);
                }
            }
        }
        table
    }

    fn rank(&self, contest: &Contest) -> Standings {
        let table = self.table(contest.entries);
        standings_from(&table.ratings(), contest.entries, table.verdicts())
    }

    // Pay each entry its prize, and the organizer what rounding leaves.
    fn pay(&mut self, contest: &Contest, standings: &Standings) {
        let currency = contest.terms.currency.client();
        let mut paid = 0;
        for (entry, &amount) in prizes(&contest.terms, contest.entries, standings)
            .iter()
            .enumerate()
        {
            if amount > 0 {
                let entry = entry as u32;
                let payee = self.entries.at(entry).get();
                currency.transfer(&payee, amount);
                paid += amount;
                log_event(&Paid {
                    entry,
                    payee,
                    amount,
                });
            }
        }
        if contest.terms.prize > paid {
            currency.transfer(&contest.organizer, contest.terms.prize - paid);
        }
    }
}

#[contract(
    throws(VersusError, thruput_erc20_if::ERC20Error),
    emits(EntryAdded, JudgeAdded, Sealed, Voted, Paid, Closed)
)]
impl Versus {
    /// Start a contest, organized by the caller, and take the prize from them, on an allowance.
    /// Call it in the transaction that deploys the contract.
    ///
    /// The currency is a token other than this contract, the prize is positive, a weight is
    /// nonzero, each judge gives 1 to [`MAX_VOTES_PER_JUDGE`] verdicts, and the end is to come.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// items before deploying it: the contest, an item for each entry and judge, one for each
    /// ordered pair of entries that a verdict reaches, and the standings.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.contest.try_get().none_if_missing().is_none(),
            VersusError::AlreadyInitialized,
        );
        ensure(Self::is_valid(&terms), VersusError::InvalidTerms);
        let organizer = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&organizer, &get_current_address(), terms.prize);
        self.contest.set_exclusive(&Contest {
            organizer,
            terms,
            phase: Phase::Setup,
            entries: 0,
            judges: 0,
            seed: SHA256Hash::default(),
        });
    }

    /// Add an entry, whose prize goes to `payee`. Returns its number. Organizer only, before the
    /// roster is sealed.
    pub fn add_entry(&mut self, payee: ContractAddress) -> u32 {
        let mut contest = self.organizing(Phase::Setup);
        let entry = contest.entries;
        ensure((entry as usize) < MAX_ENTRIES, VersusError::TooManyEntries);
        self.entries.at_mut(entry).set_exclusive(&payee);
        contest.entries += 1;
        self.contest.set_exclusive(&contest);
        log_event(&EntryAdded { entry, payee });
        entry
    }

    /// Add a judge. Organizer only, before the roster is sealed.
    pub fn add_judge(&mut self, judge: ContractAddress) {
        let mut contest = self.organizing(Phase::Setup);
        ensure(contest.judges < MAX_JUDGES, VersusError::TooManyJudges);
        let mut slot = self.judges.at_mut(&judge);
        ensure(
            slot.try_get().none_if_missing().is_none(),
            VersusError::AlreadyAJudge,
        );
        slot.set_exclusive(&0);
        contest.judges += 1;
        self.contest.set_exclusive(&contest);
        log_event(&JudgeAdded { judge });
    }

    /// Seal the roster, and open judging. Organizer only, with two entries or more and a judge.
    ///
    /// The `seed` is what every judge's matchups are drawn from. Revealed only now, once the
    /// roster is fixed, so that nobody could have chosen to judge as an address whose matchups
    /// suited them.
    pub fn seal(&mut self, seed: SHA256Hash) {
        let mut contest = self.organizing(Phase::Setup);
        ensure(
            contest.entries >= 2 && contest.judges >= 1,
            VersusError::RosterTooSmall,
        );
        ensure(
            get_block_timepoint() < contest.terms.end,
            VersusError::Ended,
        );
        contest.phase = Phase::Open;
        contest.seed = seed;
        self.contest.set_exclusive(&contest);
        log_event(&Sealed {
            entries: contest.entries,
            judges: contest.judges,
            seed,
        });
    }

    /// Call the contest off, and take the prize back. Organizer only, before the roster is
    /// sealed. Once judges may be judging, the prize is theirs to decide.
    pub fn cancel(&mut self) {
        let mut contest = self.organizing(Phase::Setup);
        contest.phase = Phase::Cancelled;
        self.contest.set_exclusive(&contest);
        contest
            .terms
            .currency
            .client()
            .transfer(&contest.organizer, contest.terms.prize);
    }

    /// The matchup `judge` is to judge next, if they have a verdict left to give and judging is
    /// open.
    pub fn next_matchup(&self, judge: ContractAddress) -> Option<Matchup> {
        let contest = self.load();
        let step = self.judges.at(&judge).try_get().none_if_missing()?;
        (contest.phase == Phase::Open
            && get_block_timepoint() < contest.terms.end
            && step < contest.terms.votes_per_judge)
            .then(|| matchup(&contest.seed, &judge, step, contest.entries))
    }

    /// Give the verdict on the caller's next matchup, as [`next_matchup`] gave it.
    ///
    /// The matchup is named, step and pair, so that a verdict meant for one matchup is never
    /// counted for another. A judge who sent a verdict twice, a retry say, finds the second
    /// refused once the first has landed, even when the next matchup happens to be the same pair.
    ///
    /// [`next_matchup`]: VersusClient::next_matchup
    pub fn vote(&mut self, claimed: Matchup, verdict: Verdict) {
        let contest = self.load();
        ensure(contest.phase == Phase::Open, VersusError::WrongPhase);
        ensure(
            get_block_timepoint() < contest.terms.end,
            VersusError::Ended,
        );
        let judge = get_caller();
        let step = self
            .judges
            .at(&judge)
            .try_get()
            .none_if_missing()
            .or_throw(VersusError::NotAJudge);
        ensure(
            step < contest.terms.votes_per_judge,
            VersusError::NoVotesLeft,
        );
        ensure(
            claimed == matchup(&contest.seed, &judge, step, contest.entries),
            VersusError::NotYourMatchup,
        );
        let Matchup { first, second, .. } = claimed;

        // Exclusive. Two verdicts from one judge in one block would both read this step and both
        // write the next. Equal writes to a key do not conflict, so without the lock both would
        // land, and the judge would have voted twice on one matchup. With it, one lands.
        self.judges.at_mut(&judge).set_exclusive(&(step + 1));

        // Additions merge: verdicts from any number of judges, on any pairs, land in one block.
        let add = match verdict {
            Verdict::First => packed_side(first, second, 2),
            Verdict::Second => packed_side(second, first, 2),
            Verdict::Tie => packed_side(first, second, 1) + packed_side(second, first, 1),
        };
        self.points.at_mut(cell(first, second)).lazy_increase(add);

        log_event(&Voted {
            judge,
            step,
            first,
            second,
            verdict,
        });
    }

    /// Where the entries stand: as of now while judging is open, and as they closed after.
    pub fn standings(&self) -> Standings {
        let contest = self.load();
        match contest.phase {
            Phase::Open => self.rank(&contest),
            Phase::Closed => self.standings.get(),
            Phase::Setup | Phase::Cancelled => throw(VersusError::WrongPhase),
        }
    }

    /// Close the contest after the end, and pay the prize by the standings. Anyone may call it.
    /// Give it [`CLOSE_GAS`].
    pub fn close(&mut self) -> Standings {
        let mut contest = self.load();
        ensure(contest.phase == Phase::Open, VersusError::WrongPhase);
        ensure(
            get_block_timepoint() >= contest.terms.end,
            VersusError::NotEnded,
        );

        let standings = self.rank(&contest);
        // Exclusive. Two closes in one block would both find the contest open, and write the same
        // standings and the same phase. Equal writes do not conflict, so without the lock both
        // would land, and pay the prize twice. With it, one lands.
        self.standings.set_exclusive(&standings);
        contest.phase = Phase::Closed;
        self.contest.set_exclusive(&contest);

        self.pay(&contest, &standings);
        log_event(&Closed {
            verdicts: standings.verdicts,
            first: u32::from(standings.order[0]),
        });
        standings
    }

    pub fn contest(&self) -> Contest {
        self.load()
    }

    /// Entry `entry`'s payee.
    pub fn entry(&self, entry: u32) -> ContractAddress {
        ensure(entry < self.load().entries, VersusError::NoSuchEntry);
        self.entries.at(entry).get()
    }

    /// The verdicts `judge` has given, or `None` if they are not a judge.
    pub fn judge(&self, judge: ContractAddress) -> Option<u32> {
        self.judges.at(&judge).try_get().none_if_missing()
    }

    /// Half-points entry `winner` has taken from entry `loser`.
    pub fn points(&self, winner: u32, loser: u32) -> u32 {
        let entries = self.load().entries;
        ensure(
            winner < entries && loser < entries,
            VersusError::NoSuchEntry,
        );
        if winner == loser {
            return 0;
        }
        let (lower_took, higher_took) = unpack_sides(self.points.at(cell(winner, loser)).get());
        if winner < loser {
            lower_took
        } else {
            higher_took
        }
    }
}
