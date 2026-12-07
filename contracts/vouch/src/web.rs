//! The trust metric: whom a web of vouches admits.
//!
//! This is the metric Raph Levien wrote for the Advogato community site ("Attack Resistant Trust
//! Metrics", Levien and Aiken). Trust flows out from one member, the seed, along vouches, like
//! water through pipes. Every member it reaches keeps one unit of it and may pass the rest on to
//! the people they vouch for, up to a capacity that shrinks with distance from the seed. Whoever
//! keeps a unit is admitted. Which members those are is a maximum flow, so the web admits as many
//! members as its capacities allow.
//!
//! - **Levels.** A member's level is how many vouches separate them from the seed, who is at
//!   level 0. The web reaches [`LEVELS`] levels, so it holds at most [`MAX_MEMBERS`] members.
//! - **Capacities.** Every level has one. A member at a level with capacity `c` keeps one unit
//!   and passes on at most `c - 1`. The last level's capacity is 1: its members are admitted, but
//!   pass nothing on, so their vouches are never read.
//! - **Attack resistance.** Anyone may vouch for anyone, including for fake members they make up.
//!   But every unit of trust that reaches a fake has come through a real member who vouched for
//!   one, and each of those passes on at most their capacity less one. However many fakes there
//!   are, and however they vouch for each other, the web admits at most the sum of `c - 1` over
//!   the real members who vouched for one.
//!
//! [`Web::discover`] reads the web by following vouches out from the seed, level by level.
//! Nobody signs up anywhere, so no list or counter is shared by everyone who joins.
//! [`Web::admit`] then finds the flow, one augmenting path at a time, each admitting one member.
//! The search for a path is breadth-first, so when trust runs short, members nearer the seed, and
//! those named earlier in a list, are admitted first.
//!
//! Each array is allocated once and never grows, since the guest's allocator never frees: the
//! web's at the size of the largest web, the flow's at the size of the web at hand. So the largest
//! web is the most memory a tally can take.

use alloc::vec;
use alloc::vec::Vec;
use thruput_sdk::ContractAddress;

/// The most people one member may vouch for.
pub const MAX_VOUCHES: usize = 6;

/// How many levels the web reaches, the seed's included.
pub const LEVELS: usize = 4;

// How many members `levels` levels can hold: the seed, and up to `MAX_VOUCHES` times as many at
// each level as at the one before.
const fn reach(levels: usize) -> usize {
    let (mut total, mut ring, mut level) = (0, 1, 0);
    while level < levels {
        total += ring;
        ring *= MAX_VOUCHES;
        level += 1;
    }
    total
}

/// The most members a web can hold: 1 + 6 + 36 + 216 = 259.
pub const MAX_MEMBERS: usize = reach(LEVELS);

// The members whose vouches the metric reads: everyone above the last level.
const MAX_VOUCHERS: usize = reach(LEVELS - 1);

// The most vouches the metric follows.
const MAX_EDGES: usize = MAX_VOUCHERS * MAX_VOUCHES;

/// Whom one member vouches for. A fixed-capacity vector, so that reading one does not allocate:
/// the guest's allocator never frees.
pub type Vouches = heapless::Vec<ContractAddress, MAX_VOUCHES>;

/// The capacity of each level, from the seed's down.
pub type Capacities = [u32; LEVELS];

// Marks in `Flow::via`. Edge indices are below all of them.
const UNSEEN: u16 = u16::MAX;
const SOURCE: u16 = u16::MAX - 1;
const PASS: u16 = u16::MAX - 2;
const _: () = assert!(MAX_EDGES < PASS as usize);
const _: () = assert!(2 * MAX_MEMBERS < PASS as usize);

/// Whether `capacities` can steer a web: each at least 1, none above the one before, and the last
/// exactly 1.
pub fn valid(capacities: &Capacities) -> bool {
    capacities[LEVELS - 1] == 1 && capacities.windows(2).all(|pair| pair[0] >= pair[1])
}

/// Everyone within reach of the seed, and the vouches between them that the metric follows.
pub struct Web {
    // Members in the order they were found: the seed, then level by level. The members above the
    // last level, the vouchers, come first.
    members: Vec<ContractAddress>,
    levels: Vec<u8>,
    // Indices into `members`, in the order of their addresses, to look a name up by binary search.
    sorted: Vec<u16>,
    // The vouches, grouped by voucher: voucher `i`'s are `from_first[i]..from_first[i + 1]`.
    from_first: Vec<u16>,
    // Each vouch's voucher, and the member it names.
    from: Vec<u16>,
    to: Vec<u16>,
}

impl Web {
    /// Read the web out from `seed`: `vouches_of` gives whom a member vouches for.
    ///
    /// It is asked once for each member above the last level, and for no one else, so at most
    /// 1 + 6 + 36 = 43 times. Vouches for oneself are passed over.
    pub fn discover(
        seed: ContractAddress,
        mut vouches_of: impl FnMut(&ContractAddress) -> Option<Vouches>,
    ) -> Self {
        let mut web = Web {
            members: Vec::with_capacity(MAX_MEMBERS),
            levels: Vec::with_capacity(MAX_MEMBERS),
            sorted: Vec::with_capacity(MAX_MEMBERS),
            from_first: Vec::with_capacity(MAX_VOUCHERS + 1),
            from: Vec::with_capacity(MAX_EDGES),
            to: Vec::with_capacity(MAX_EDGES),
        };
        web.add(seed, 0, 0);

        // Members are found level by level, so the vouchers are the ones before the first member
        // of the last level.
        let mut voucher = 0;
        while voucher < web.members.len() && usize::from(web.levels[voucher]) < LEVELS - 1 {
            web.from_first.push(web.from.len() as u16);
            let (address, level) = (web.members[voucher], web.levels[voucher]);
            for named in vouches_of(&address).unwrap_or_default() {
                let to = match web.find(&named) {
                    Ok(found) => found,
                    Err(place) => web.add(named, level + 1, place),
                };
                if usize::from(to) != voucher {
                    web.from.push(voucher as u16);
                    web.to.push(to);
                }
            }
            voucher += 1;
        }
        web.from_first.push(web.from.len() as u16);
        web
    }

    /// How many members the web holds.
    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// The members, in the order they were found: the seed first, then level by level.
    pub fn members(&self) -> &[ContractAddress] {
        &self.members
    }

    /// Each member's level, in the order of [`members`](Self::members).
    pub fn levels(&self) -> &[u8] {
        &self.levels
    }

    /// The vouches the metric follows, as pairs of indices into [`members`](Self::members): who
    /// vouched, and for whom.
    pub fn vouches(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.from
            .iter()
            .zip(&self.to)
            .map(|(&from, &to)| (usize::from(from), usize::from(to)))
    }

    /// Who the web admits when trust flows from the seed at `capacities`, which must be
    /// [`valid`]: a flag for each member, in the order of [`members`](Self::members).
    pub fn admit(&self, capacities: &Capacities) -> Vec<bool> {
        let mut flow = Flow::new(self, capacities);
        let mut admitted = 0;
        while admitted < self.len() && flow.augment() {
            admitted += 1;
        }
        flow.admitted
    }

    // Where `named` is in `sorted`: found, or where it would go.
    fn find(&self, named: &ContractAddress) -> Result<u16, usize> {
        self.sorted
            .binary_search_by(|&i| self.members[usize::from(i)].cmp(named))
            .map(|place| self.sorted[place])
    }

    fn add(&mut self, member: ContractAddress, level: u8, place: usize) -> u16 {
        let index = self.members.len() as u16;
        self.members.push(member);
        self.levels.push(level);
        self.sorted.insert(place, index);
        index
    }

    fn vouches_by(&self, member: usize) -> core::ops::Range<usize> {
        if member + 1 < self.from_first.len() {
            usize::from(self.from_first[member])..usize::from(self.from_first[member + 1])
        } else {
            0..0
        }
    }
}

// A flow of trust through a web, and the search for more.
//
// Each member has two places trust can be: `in`, where it arrives, and `out`, where the member
// passes it on. Trust at `in` may go to the member themselves, admitting them, if they have not
// been, or to `out`, up to their capacity less one. Trust at `out` may go along any of their
// vouches to the `in` of the member named, without limit. The seed's `in` is the source.
//
// A search can also send trust back the way some has already come, which reroutes it: that is
// what makes the result a maximum flow, and not just whatever the order of the search found.
struct Flow<'a> {
    web: &'a Web,
    capacities: &'a Capacities,
    // How much each member passes on, of their capacity.
    passed: Vec<u16>,
    // How much each vouch carries.
    carried: Vec<u16>,
    admitted: Vec<bool>,
    // The vouches into each member, to send trust back along: member `i`'s are
    // `into[into_first[i]..into_first[i + 1]]`.
    into_first: Vec<u16>,
    into: Vec<u16>,
    // The search: for each place (`2 * i` is member `i`'s `in`, `2 * i + 1` their `out`), how it
    // was reached, and the places in the order they were reached.
    via: Vec<u16>,
    queue: Vec<u16>,
}

impl<'a> Flow<'a> {
    fn new(web: &'a Web, capacities: &'a Capacities) -> Self {
        let n = web.len();
        // Group the vouches by the member they name, by counting.
        let mut into_first = vec![0u16; n + 1];
        for &to in &web.to {
            into_first[usize::from(to) + 1] += 1;
        }
        for i in 0..n {
            into_first[i + 1] += into_first[i];
        }
        let mut next = into_first.clone();
        let mut into = vec![0u16; web.to.len()];
        for (edge, &to) in web.to.iter().enumerate() {
            into[usize::from(next[usize::from(to)])] = edge as u16;
            next[usize::from(to)] += 1;
        }
        drop(next);

        Flow {
            web,
            capacities,
            passed: vec![0; n],
            carried: vec![0; web.to.len()],
            admitted: vec![false; n],
            into_first,
            into,
            via: vec![UNSEEN; 2 * n],
            queue: Vec::with_capacity(2 * n),
        }
    }

    fn can_pass(&self, member: usize) -> bool {
        let capacity = self.capacities[usize::from(self.web.levels[member])];
        u32::from(self.passed[member]) + 1 < capacity
    }

    // Find a shortest way to send one more unit of trust from the seed to someone not yet
    // admitted, and send it, admitting them. False if there is none: the flow is a maximum.
    fn augment(&mut self) -> bool {
        self.via.fill(UNSEEN);
        self.queue.clear();
        self.via[0] = SOURCE;
        self.queue.push(0);

        let mut head = 0;
        while head < self.queue.len() {
            let place = self.queue[head];
            head += 1;
            let member = usize::from(place / 2);
            if place.is_multiple_of(2) {
                // Trust arriving at `member`.
                if !self.admitted[member] {
                    self.send(place);
                    return true;
                }
                if self.can_pass(member) {
                    self.reach(place + 1, PASS);
                }
                for i in
                    usize::from(self.into_first[member])..usize::from(self.into_first[member + 1])
                {
                    let edge = usize::from(self.into[i]);
                    if self.carried[edge] > 0 {
                        self.reach(2 * self.web.from[edge] + 1, edge as u16);
                    }
                }
            } else {
                // Trust `member` passes on.
                for edge in self.web.vouches_by(member) {
                    self.reach(2 * self.web.to[edge], edge as u16);
                }
                if self.passed[member] > 0 {
                    self.reach(place - 1, PASS);
                }
            }
        }
        false
    }

    fn reach(&mut self, place: u16, via: u16) {
        if self.via[usize::from(place)] == UNSEEN {
            self.via[usize::from(place)] = via;
            self.queue.push(place);
        }
    }

    // Send a unit along the path the search took to `end`, a member's `in`, and admit them.
    fn send(&mut self, end: u16) {
        self.admitted[usize::from(end / 2)] = true;
        let mut place = end;
        loop {
            let member = usize::from(place / 2);
            match self.via[usize::from(place)] {
                SOURCE => return,
                PASS if !place.is_multiple_of(2) => {
                    self.passed[member] += 1;
                    place -= 1;
                }
                PASS => {
                    self.passed[member] -= 1;
                    place += 1;
                }
                edge => {
                    let edge = usize::from(edge);
                    if place.is_multiple_of(2) {
                        // Along the vouch, to the member it names.
                        self.carried[edge] += 1;
                        place = 2 * self.web.from[edge] + 1;
                    } else {
                        // Back along it, to its voucher.
                        self.carried[edge] -= 1;
                        place = 2 * self.web.to[edge];
                    }
                }
            }
        }
    }
}
