//! Whose vote each member's weight follows, and the count that results.
//!
//! A member either votes, or ranks up to [`MAX_RANKS`] delegates: the people it trusts to vote for
//! it, in order. A delegate may have delegates of its own, so a member's weight can pass along a
//! chain of delegations until it reaches someone who voted. Chains can fail: a delegate may not
//! vote and delegate to nobody, or two members may delegate to each other. With one delegate each,
//! every member behind such a failure loses its vote. Ranking more than one lets the weight go
//! another way.
//!
//! With several ways to go, a rule has to pick one. This one is *breadth-first delegation*, from
//! Brill, Delemazure, George, Lackner and Schmidt-Kraepelin, "Liquid Democracy with Ranked
//! Delegations" (AAAI 2022):
//!
//! - A member's weight takes the **shortest** chain of delegations that ends at someone who voted.
//!   Every hop past the first is someone the member did not choose, so fewer hops keep the
//!   decision closer to the member's own trust.
//! - Among chains equally short, it takes the one whose first hop the member ranked highest, then
//!   the one whose second hop that delegate ranked highest, and so on.
//! - If no chain reaches a voter, the weight is not counted. It is reported as `unrepresented`.
//!
//! The rule has a property the tests check on random assemblies, and that a member can rely on:
//! **whoever carries your weight carries it the way they carry their own.** If your chain passes
//! through Ben, the rest of it is exactly Ben's chain, so your weight ends at the same vote as
//! his. That is not true of every rule: following each member's first choice as far as it goes,
//! and backing up where it fails, can send your weight through Ben to a vote his own weight does
//! not go to.
//!
//! It takes one pass, in time linear in the members and their delegations: a breadth-first
//! search from everyone who voted, backward along the delegations, gives each member its
//! distance from a vote. A member's next hop is then its highest-ranked delegate that is one hop
//! closer. Each delegate's own next hop is chosen the same way, so the chains are consistent.
//!
//! A member can also vote *late*, after the motion is frozen (see [`Relay`](crate::Relay)). A late
//! vote decides the member's own weight and nobody else's: whoever delegates to the member still
//! follows the chain as it stood at the freeze.
//!
//! # Memory
//!
//! A contract's heap is what the guest's 64 KiB leave after the stack and statics, and it is never
//! freed during a call. So the count keeps each member in 12 bytes, numbers seats with `u16`, and
//! allocates every list at its final size: about 30 bytes a member in all, when every member ranks
//! three delegates. That is what sets [`MAX_MEMBERS`](crate::MAX_MEMBERS).

use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::*;

/// A member's place in the assembly, counting from zero in the order members were enrolled.
pub type Seat = u32;

/// The most delegates a member can rank.
pub const MAX_RANKS: u32 = 3;

/// The fewest options a motion can offer.
pub const MIN_OPTIONS: u32 = 2;

/// The most options a motion can offer.
pub const MAX_OPTIONS: u32 = 8;

/// The most members [`resolve`] takes. Seats, and the places where each seat's rankers start in a
/// list of every delegation, are numbered with `u16`, below `u16::MAX`.
// `(1 << u16::BITS) - 2` is `u16::MAX - 1`, as a `u32`.
pub const MAX_ELECTORS: u32 = ((1 << u16::BITS) - 2) / MAX_RANKS;

/// Each option's weight, indexed by option.
pub type Totals = VecM<u64, MAX_OPTIONS>;

// No seat, no distance, no option: each list's largest value, which no real one reaches.
const NOBODY: u16 = u16::MAX;
const UNREACHED: u16 = u16::MAX;
const NO_OPTION: u8 = u8::MAX;

/// One member, as the count sees it, whether or not it voted.
#[derive(Clone, Copy, Debug)]
pub struct Elector {
    weight: u32,
    // Highest-ranked first, then `NOBODY`.
    delegates: [u16; MAX_RANKS as usize],
    vote: u8,
    late: u8,
}

impl Elector {
    /// A member of weight `weight`, whose delegates, highest-ranked first, are `delegates` as
    /// they stood at the freeze. `vote` is its vote from before the freeze, which its delegators
    /// follow. `late` is its vote from after it, which decides its own weight and nobody else's.
    ///
    /// There are at most [`MAX_RANKS`] delegates, each a seat below [`MAX_ELECTORS`], and each
    /// option is below [`MAX_OPTIONS`]. A member who voted decides its own weight, so its
    /// delegates are not followed.
    pub fn new(weight: u32, delegates: &[Seat], vote: Option<u32>, late: Option<u32>) -> Self {
        let mut ranked = [NOBODY; MAX_RANKS as usize];
        assert!(
            delegates.len() <= ranked.len(),
            "at most `MAX_RANKS` delegates"
        );
        for (slot, &delegate) in ranked.iter_mut().zip(delegates) {
            assert!(delegate < MAX_ELECTORS, "a seat below `MAX_ELECTORS`");
            *slot = u16::try_from(delegate).expect("at most `MAX_ELECTORS`");
        }
        let option = |o: Option<u32>| {
            o.map_or(NO_OPTION, |o| {
                assert!(o < MAX_OPTIONS, "an option below `MAX_OPTIONS`");
                u8::try_from(o).expect("fits, as `MAX_OPTIONS` does")
            })
        };
        Self {
            weight,
            delegates: ranked,
            vote: option(vote),
            late: option(late),
        }
    }

    /// Its vote from before the freeze.
    pub fn vote(&self) -> Option<u32> {
        (self.vote != NO_OPTION).then_some(u32::from(self.vote))
    }

    /// Its vote from after the freeze.
    pub fn late(&self) -> Option<u32> {
        (self.late != NO_OPTION).then_some(u32::from(self.late))
    }

    // Its delegates, highest-ranked first.
    fn delegates(&self) -> impl Iterator<Item = usize> {
        self.delegates
            .into_iter()
            .take_while(|&d| d != NOBODY)
            .map(usize::from)
    }
}

/// Where each member's weight goes.
pub struct Resolution<'a> {
    electors: &'a [Elector],
    // Delegations between each member and the vote its weight reaches, or `UNREACHED`.
    hops: Vec<u16>,
    // The voter whose vote each member's weight follows, or `NOBODY`.
    voter: Vec<u16>,
}

impl Resolution<'_> {
    /// The member whose vote from before the freeze the weight of the member at `seat` follows:
    /// the member itself if it cast one, and `None` if no chain of its delegations reaches one.
    pub fn voter(&self, seat: Seat) -> Option<Seat> {
        let voter = self.voter[to_index(seat)];
        (voter != NOBODY).then_some(Seat::from(voter))
    }

    /// How many delegations lie between the member at `seat` and its voter.
    pub fn hops(&self, seat: Seat) -> Option<u32> {
        let hops = self.hops[to_index(seat)];
        (hops != UNREACHED).then_some(u32::from(hops))
    }

    /// The delegate the weight of the member at `seat` passes to: its highest-ranked delegate one
    /// hop nearer a vote. `None` if it voted, or reaches no vote.
    pub fn next_hop(&self, seat: Seat) -> Option<Seat> {
        let hops = self.hops(seat).filter(|&h| h > 0)?;
        let delegate = self.electors[to_index(seat)]
            .delegates()
            .find(|&d| self.hops[d] != UNREACHED && u32::from(self.hops[d]) + 1 == hops)
            .expect("the search reached this member through a delegate one hop nearer");
        Some(to_seat(delegate))
    }

    /// The option the weight of the member at `seat` goes to: its late vote if it cast one, and
    /// otherwise its voter's vote, or `None` if no chain reaches a vote.
    pub fn choice(&self, seat: Seat) -> Option<u32> {
        let voter = self.voter(seat).map(|v| &self.electors[to_index(v)]);
        self.electors[to_index(seat)]
            .late()
            .or_else(|| voter?.vote())
    }
}

/// The result of counting a motion.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The weight behind each option, indexed by option.
    pub totals: Totals,
    /// The weight of members who did not vote and whose delegations reach no vote.
    pub unrepresented: u64,
    /// The option with the most weight, or `None` if two or more share the most, or nothing was
    /// counted.
    pub winner: Option<u32>,
    /// The most weight whose way one member's votes decided: its own, if it voted, and that of
    /// everyone whose chain ends at its vote from before the freeze.
    pub heaviest: u64,
    /// The longest chain of delegations any counted weight followed.
    pub longest: u32,
}

/// Breadth-first delegation: where the weight of each of `electors` goes, `electors[s]` being the
/// member at seat `s`. There are at most [`MAX_ELECTORS`], and each delegate is one of them.
pub fn resolve(electors: &[Elector]) -> Resolution<'_> {
    let count = electors.len();
    assert!(count <= to_index(MAX_ELECTORS), "at most `MAX_ELECTORS`");
    let rankers = Rankers::new(electors);

    // A breadth-first search from the voters, backward along the delegations. `order` lists the
    // members reached, nearest first: every member comes after the delegate it is one hop behind.
    let mut hops = vec![UNREACHED; count];
    let mut order: Vec<u16> = Vec::with_capacity(count);
    for (index, elector) in electors.iter().enumerate() {
        if elector.vote().is_some() {
            hops[index] = 0;
            order.push(to_seat16(index));
        }
    }
    let mut searched = 0;
    while let Some(&reached) = order.get(searched) {
        searched += 1;
        let reached = usize::from(reached);
        let behind = hops[reached] + 1;
        for &ranker in rankers.of(reached) {
            let index = usize::from(ranker);
            if hops[index] == UNREACHED {
                hops[index] = behind;
                order.push(ranker);
            }
        }
    }

    // A member who voted is its own voter. Any other follows its next hop, which comes before it
    // in `order`, to that delegate's voter.
    let mut resolution = Resolution {
        electors,
        hops,
        voter: vec![NOBODY; count],
    };
    for &seat16 in &order {
        let index = usize::from(seat16);
        resolution.voter[index] = match resolution.next_hop(Seat::from(seat16)) {
            Some(delegate) => resolution.voter[to_index(delegate)],
            None => seat16,
        };
    }
    resolution
}

/// Count a motion with `options` options: each member's weight goes to its late vote if it cast
/// one, and otherwise to the vote its chain of delegations ends at. Every vote is one of the
/// options, and the members' weights add up to at most `u32::MAX`.
pub fn count_votes(electors: &[Elector], options: u32) -> Outcome {
    let resolution = resolve(electors);
    let mut totals = vec![0u64; to_index(options)];
    let mut unrepresented = 0u64;
    // The weight each member decided: its own if it voted late, and its followers' if it voted
    // before the freeze.
    let mut decided = vec![0u32; electors.len()];
    let mut longest = 0u32;

    for (seat, elector) in (0..).zip(electors) {
        let weight = u64::from(elector.weight);
        match resolution.choice(seat) {
            Some(option) => totals[to_index(option)] += weight,
            None => unrepresented += weight,
        }
        let decider = match elector.late() {
            Some(_) => Some(seat),
            None => resolution.voter(seat),
        };
        if let Some(decider) = decider {
            decided[to_index(decider)] += elector.weight;
        }
        if elector.late().is_none() {
            longest = longest.max(resolution.hops(seat).unwrap_or(0));
        }
    }

    let winner = winner(&totals);
    Outcome {
        totals: totals.try_into().expect("at most `MAX_OPTIONS` options"),
        unrepresented,
        winner,
        heaviest: decided.into_iter().max().map_or(0, u64::from),
        longest,
    }
}

/// The option with the most weight, if exactly one has it and it is more than nothing.
fn winner(totals: &[u64]) -> Option<u32> {
    let most = totals.iter().copied().max().filter(|&most| most > 0)?;
    let mut leaders = (0..).zip(totals).filter(|&(_, &total)| total == most);
    let (first, _) = leaders.next()?;
    match leaders.next() {
        Some(_) => None,
        None => Some(first),
    }
}

/// For each seat, the members who rank it: the delegations, reversed.
///
/// Kept as one flat list, grouped by delegate, with each group's start: two allocations however
/// many members there are. Only members who did not vote are listed, since a voter's delegations
/// are not followed.
struct Rankers {
    starts: Vec<u16>,
    rankers: Vec<u16>,
}

impl Rankers {
    fn new(electors: &[Elector]) -> Self {
        let count = electors.len();
        let delegations = || {
            electors
                .iter()
                .enumerate()
                .filter(|(_, e)| e.vote().is_none())
                .flat_map(|(index, e)| e.delegates().map(move |d| (index, d)))
        };

        // At most `MAX_RANKS` delegations for each of at most `MAX_ELECTORS` members: every start
        // fits a `u16`.
        let mut starts = vec![0u16; count + 1];
        for (_, delegate) in delegations() {
            starts[delegate + 1] += 1;
        }
        for index in 0..count {
            starts[index + 1] += starts[index];
        }
        let total = starts[count];
        let mut rankers = vec![NOBODY; usize::from(total)];
        // Fill each group from its end, moving its start back to where it began.
        for (ranker, delegate) in delegations() {
            starts[delegate + 1] -= 1;
            rankers[usize::from(starts[delegate + 1])] = to_seat16(ranker);
        }
        // `starts[d + 1]` now holds where group `d` begins; shift them into place.
        starts.copy_within(1.., 0);
        starts[count] = total;
        Self { starts, rankers }
    }

    /// The members who rank `delegate`.
    fn of(&self, delegate: usize) -> &[u16] {
        let start = usize::from(self.starts[delegate]);
        let end = usize::from(self.starts[delegate + 1]);
        &self.rankers[start..end]
    }
}

/// A seat or option as an index.
fn to_index(n: u32) -> usize {
    usize::try_from(n).expect("a u32 fits a usize")
}

/// An index as a seat.
fn to_seat(index: usize) -> Seat {
    Seat::try_from(index).expect("at most `MAX_ELECTORS`")
}

/// An index as a compact seat.
fn to_seat16(index: usize) -> u16 {
    u16::try_from(index).expect("at most `MAX_ELECTORS`")
}
