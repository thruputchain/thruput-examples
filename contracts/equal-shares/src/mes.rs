//! The Method of Equal Shares, for a budget and projects that voters approve with stake.
//!
//! Each voter gets a share of the budget in proportion to their stake. A project is bought by its
//! supporters out of their shares: each pays the same price per unit of stake, or whatever they
//! have left if that is less. Of the projects whose supporters can still afford them, the method
//! buys the one with the lowest price, and repeats until nothing more is affordable. What is left
//! over nobody could spend.
//!
//! So a group holding a third of the stake controls a third of the budget, and spends it on the
//! projects it approves, however the rest vote. Under approval voting a majority funds its own
//! projects first and can spend everything; here it spends only its share. This is the rule of
//! Peters and Skowron (2020), with approval utilities, weighted by stake. Cities run it for their
//! participatory budgets: see <https://equalshares.net>.
//!
//! # Ballots
//!
//! A ballot is the set of projects a voter approves, as bits: bit `j` for project `j`. Voters
//! with the same ballot always pay alike, so the method takes the stake behind each ballot and
//! never needs to know who staked it. With at most [`MAX_PROJECTS`] projects there are at most
//! [`BALLOTS`] ballots, which bounds the work however many vote. It also means that splitting a
//! stake between addresses that cast the same ballot changes nothing.
//!
//! # Arithmetic
//!
//! A ballot's share is kept per unit of stake, in fixed point: what is left of it is `share`
//! less what it has paid, `2^-scale` currency units per unit of stake. The scale is chosen so
//! that a share fills 127 bits, and every product of a share and a stake fits a [`U256`].
//!
//! Rounding goes the voters' way, so that it never stops a group buying what its share pays for
//! exactly: a share rounds up, and a price rounds down. Each rounding is less than a unit of fixed
//! point per unit of stake, so all of them together, on the shares and on at most ten purchases,
//! come to less than `11 * total / 2^scale` currency units. The scale is at least
//! `bits(total) + 4`, which makes that less than one unit. The costs of the projects bought are
//! whole units, and together they are less than the budget plus one, so they never exceed it.
//!
//! A ballot pays the price of each project it supports that is bought, and once it has paid all
//! it had it pays nothing more. So what it has left depends only on which of the bought projects
//! it supports: the method keeps what each bought project charged, not each ballot's balance. Two
//! tables of 32 entries, for the low and the high half of a ballot's bits, give what a ballot has
//! paid in two lookups.
//!
//! # Order
//!
//! A price is found by going through a project's supporters in order of what they have left. The
//! method keeps every ballot in one list in that order, rather than sorting each project's
//! supporters. Buying a project takes the same price from each of its supporters, or all they
//! have, so they stay in order among themselves, as do the rest; one merge puts the two back
//! together.

use alloc::vec::Vec;
use thruput_sdk::U256;

/// The most projects a round can have.
///
/// The tally keeps a stake for each of the `2^MAX_PROJECTS` ballots, 16 KiB of the guest's 64.
pub const MAX_PROJECTS: usize = 10;

/// How many ballots there can be: every set of projects.
pub const BALLOTS: usize = 1 << MAX_PROJECTS;

// The rounding a tally does is under `(MAX_PROJECTS + 1) * total / 2^scale`, and the scale is at
// least `bits(total) + 4`: under a unit, while there are at most 15 projects.
const _: () = assert!(MAX_PROJECTS + 1 < 1 << 4);

// Projects in the low half of a ballot's bits, and how many sets of them there are; the same for
// the high half.
const LOW_BITS: usize = MAX_PROJECTS / 2;
const LOW_SETS: usize = 1 << LOW_BITS;
const HIGH_SETS: usize = 1 << (MAX_PROJECTS - LOW_BITS);

/// What the method bought.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The projects bought, as a ballot is written: bit `j` for project `j`.
    pub funded: u32,

    /// The projects bought, in the order the method bought them. The first `count` are used.
    pub order: [u8; MAX_PROJECTS],

    /// How many projects were bought.
    pub count: usize,

    /// What the projects bought cost, together. Never more than the budget.
    pub spent: u128,
}

impl Selection {
    /// The projects bought, in the order the method bought them.
    pub fn order(&self) -> &[u8] {
        &self.order[..self.count]
    }
}

/// Run the Method of Equal Shares.
///
/// `costs[j]` is what project `j` costs, and `stakes[b]` the stake behind ballot `b`, so `stakes`
/// has `2^costs.len()` entries. A budget of `2^122` or more is taken as `2^122 - 1`, which can
/// only spend less. If the stakes add up to `2^127` or more, they are halved together until they
/// do not, which keeps their proportions to within a unit.
///
/// Of two projects at one price, the method buys the one with more stake behind it, and of two
/// with the same stake too, the one with the lower index.
pub fn equal_shares(budget: u128, costs: &[u128], stakes: &[u128]) -> Selection {
    let projects = costs.len();
    assert!(projects <= MAX_PROJECTS && stakes.len() == 1 << projects);
    let budget = budget.min((1 << 122) - 1);

    let total = stakes
        .iter()
        .fold(U256::ZERO, |sum, &stake| sum + U256::from(stake));
    let halvings = total.bit_len().saturating_sub(127);
    let total = u128::try_from(total >> halvings).expect("halved below 2^127");

    let mut selection = Selection::default();
    if budget == 0 || total == 0 {
        return selection;
    }

    // Everyone's share of the budget per unit of stake, `budget / total` rounded up, with `scale`
    // fractional bits. The budget is below 2^122, so the scale is at least `bits(total) + 4`, and
    // the rounding, under `(MAX_PROJECTS + 1) * total / 2^scale`, is below a unit. `budget *
    // 2^scale` is below `2^(126 + bits(total))`, so the share is at most 2^127, and any share times
    // any stake is below 2^254.
    let scale = 126 + bits(total) - bits(budget);
    let share = u128::try_from((U256::from(budget) << scale).ceil_div(U256::from(total)))
        .expect("a share is at most 2^127");

    let mut ledger = Ledger {
        stakes,
        halvings,
        share,
        paid_low: [0; LOW_SETS],
        paid_high: [0; HIGH_SETS],
        // Every ballot starts with the same share, so any order is in order.
        order: (0..stakes.len() as u16)
            .filter(|&ballot| stakes[usize::from(ballot)] >> halvings > 0)
            .collect(),
        supporters: Vec::with_capacity(stakes.len() / 2),
    };

    // Projects whose supporters cannot afford them. Shares only shrink, so they never will.
    let mut out_of_reach = 0u32;
    loop {
        // The cheapest project still within reach: its price, the stake behind it, and its index.
        let mut cheapest: Option<(u128, u128, usize)> = None;
        for (project, &cost) in costs.iter().enumerate() {
            if (selection.funded | out_of_reach) & (1 << project) != 0 {
                continue;
            }
            let Some((price, support)) = ledger.price(project, cost, budget, scale) else {
                out_of_reach |= 1 << project;
                continue;
            };
            if cheapest.is_none_or(|(best, best_support, _)| {
                price < best || (price == best && support > best_support)
            }) {
                cheapest = Some((price, support, project));
            }
        }

        let Some((price, _, project)) = cheapest else {
            return selection;
        };
        ledger.charge(project, price);
        selection.funded |= 1 << project;
        selection.order[selection.count] = project as u8;
        selection.count += 1;
        selection.spent += costs[project];
    }
}

// The number of bits `x` takes.
fn bits(x: u128) -> u32 {
    128 - x.leading_zeros()
}

// Whether `ballot` approves `project`.
fn supports(ballot: u16, project: usize) -> bool {
    usize::from(ballot) & (1 << project) != 0
}

// What each ballot has left, kept as what each bought project charged, and the ballots in order
// of it.
struct Ledger<'a> {
    stakes: &'a [u128],
    halvings: u32,

    // Each ballot's share per unit of stake, before it paid for anything.
    share: u128,

    // What a ballot has paid per unit of stake, for the bought projects among its low bits and
    // among its high bits. Saturating: a ballot that has paid its share has nothing left, however
    // much more its projects charged.
    paid_low: [u128; LOW_SETS],
    paid_high: [u128; HIGH_SETS],

    // The ballots with stake behind them, least left first.
    order: Vec<u16>,

    // Scratch space for reordering, allocated once: the guest's allocator never frees.
    supporters: Vec<u16>,
}

impl Ledger<'_> {
    fn stake(&self, ballot: u16) -> u128 {
        self.stakes[usize::from(ballot)] >> self.halvings
    }

    // What `ballot` has left of its share, per unit of stake.
    fn left(&self, ballot: u16) -> u128 {
        let ballot = usize::from(ballot);
        let paid =
            self.paid_low[ballot % LOW_SETS].saturating_add(self.paid_high[ballot / LOW_SETS]);
        self.share.saturating_sub(paid)
    }

    // The lowest price per unit of stake at which the supporters of `project` can pay `cost`
    // between them, each paying the price or all they have left, and the stake behind the
    // project. `None` if they cannot afford it at any price.
    fn price(&self, project: usize, cost: u128, budget: u128, scale: u32) -> Option<(u128, u128)> {
        if cost > budget {
            return None;
        }
        // The cost in the shares' fixed point: below 2^253, since the cost is within the budget.
        let mut owed = U256::from(cost) << scale;
        let supporters = || {
            self.order
                .iter()
                .copied()
                .filter(move |&ballot| supports(ballot, project))
        };
        let support: u128 = supporters().map(|ballot| self.stake(ballot)).sum();
        if owed.is_zero() {
            // Free, so nobody pays.
            return Some((0, support));
        }

        // Fill from the bottom: the supporters with least left go first, paying all they have,
        // until the price the rest would pay is within what the next one has left. Since the
        // price exceeded what each earlier one had, it is also at least that. If it is still
        // beyond the last one, they cannot afford it.
        let mut rest = support;
        for ballot in supporters() {
            let (left, stake) = (self.left(ballot), self.stake(ballot));
            if owed <= U256::widening_mul_u128(left, rest) {
                // Rounded down: the supporters pay less than the cost by under a unit of fixed
                // point per unit of stake, which the scale leaves room for.
                let price = owed / U256::from(rest);
                return Some((u128::try_from(price).expect("within a share"), support));
            }
            // More than `left * stake`, since `rest` includes `stake`.
            owed -= U256::widening_mul_u128(left, stake);
            rest -= stake;
        }
        None
    }

    // Record that every ballot supporting `project` paid `price` per unit of stake, or all it had
    // left, and put the ballots back in order.
    fn charge(&mut self, project: usize, price: u128) {
        let (table, bit): (&mut [u128], usize) = if project < LOW_BITS {
            (&mut self.paid_low, project)
        } else {
            (&mut self.paid_high, project - LOW_BITS)
        };
        for (set, paid) in table.iter_mut().enumerate() {
            if set & (1 << bit) != 0 {
                *paid = paid.saturating_add(price);
            }
        }

        // The supporters all paid the same price, or all they had, so they are still in order
        // among themselves, and so are the rest. Take the supporters out, close up the rest, and
        // merge the two from the back.
        let mut supporters = core::mem::take(&mut self.supporters);
        supporters.clear();
        let mut kept = 0;
        for at in 0..self.order.len() {
            let ballot = self.order[at];
            if supports(ballot, project) {
                supporters.push(ballot);
            } else {
                self.order[kept] = ballot;
                kept += 1;
            }
        }
        let mut end = self.order.len();
        while let Some(&supporter) = supporters.last() {
            end -= 1;
            if kept > 0 && self.left(self.order[kept - 1]) > self.left(supporter) {
                kept -= 1;
                self.order[end] = self.order[kept];
            } else {
                self.order[end] = supporter;
                supporters.pop();
            }
        }
        self.supporters = supporters;
    }
}
