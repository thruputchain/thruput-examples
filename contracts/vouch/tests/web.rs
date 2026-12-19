//! The trust metric on its own, with no contract: who it finds, who it admits, and what fakes it
//! lets in. Most of these check it against simple, independent versions over thousands of random
//! webs.

use std::collections::{BTreeMap, VecDeque};
use thruput_sdk::*;
use vouch::web::{Capacities, LEVELS, MAX_MEMBERS, MAX_VOUCHES, Vouches, Web, valid};

// A small, seeded generator, so that every run checks the same webs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

fn person(i: usize) -> ContractAddress {
    ContractAddress::named(&format!("person-{i}"))
}

// Who vouches for whom, by number. Person 0 is the seed.
type Vouching = BTreeMap<usize, Vec<usize>>;

fn discover(vouching: &Vouching) -> Web {
    let by_address: BTreeMap<ContractAddress, Vouches> = vouching
        .iter()
        .map(|(&voucher, named)| (person(voucher), named.iter().map(|&i| person(i)).collect()))
        .collect();
    Web::discover(person(0), |member| by_address.get(member).cloned())
}

// Up to `MAX_VOUCHES` distinct people from `0..people`, none of them `voucher`.
fn some_of(rng: &mut Rng, voucher: usize, people: std::ops::Range<usize>) -> Vec<usize> {
    let mut named = Vec::new();
    for _ in 0..rng.below(MAX_VOUCHES + 1) {
        let pick = people.start + rng.below(people.len());
        if pick != voucher && !named.contains(&pick) {
            named.push(pick);
        }
    }
    named
}

fn random_capacities(rng: &mut Rng) -> Capacities {
    let mut capacities = [1; LEVELS];
    for level in (0..LEVELS - 1).rev() {
        capacities[level] = capacities[level + 1] + rng.below(12) as u32;
    }
    assert!(valid(&capacities));
    capacities
}

// Everyone within `LEVELS - 1` vouches of the seed, and their levels, found by a plain
// breadth-first search, following only the vouches of those above the last level.
fn reference_levels(vouching: &Vouching) -> BTreeMap<usize, u8> {
    let mut levels = BTreeMap::from([(0, 0u8)]);
    let mut queue = VecDeque::from([0]);
    while let Some(voucher) = queue.pop_front() {
        let level = levels[&voucher];
        if usize::from(level) == LEVELS - 1 {
            continue;
        }
        for &named in vouching.get(&voucher).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(entry) = levels.entry(named) {
                entry.insert(level + 1);
                queue.push_back(named);
            }
        }
    }
    levels
}

// The maximum flow through the web, by plain augmenting paths over an explicit table of
// capacities: each member a pair of places, `in` and `out`, as `web` describes, plus a sink. If
// `only` is given, only those members may keep a unit.
fn reference_max_flow(web: &Web, capacities: &Capacities, only: Option<&[bool]>) -> usize {
    let n = web.len();
    let sink = 2 * n;
    let mut residual = vec![vec![0i64; 2 * n + 1]; 2 * n + 1];
    for (i, &level) in web.levels().iter().enumerate() {
        if only.is_none_or(|only| only[i]) {
            residual[2 * i][sink] = 1;
        }
        residual[2 * i][2 * i + 1] = i64::from(capacities[usize::from(level)]) - 1;
    }
    for (from, to) in web.vouches() {
        residual[2 * from + 1][2 * to] = i64::MAX / 4;
    }

    let mut flow = 0;
    loop {
        // A depth-first search for any path from the seed's `in` to the sink.
        let mut parent = vec![usize::MAX; 2 * n + 1];
        parent[0] = 0;
        let mut stack = vec![0];
        while let Some(at) = stack.pop() {
            for next in 0..=2 * n {
                if residual[at][next] > 0 && parent[next] == usize::MAX {
                    parent[next] = at;
                    stack.push(next);
                }
            }
        }
        if parent[sink] == usize::MAX {
            return flow;
        }
        let mut at = sink;
        while at != 0 {
            let before = parent[at];
            residual[before][at] -= 1;
            residual[at][before] += 1;
            at = before;
        }
        flow += 1;
    }
}

// Each member's number, in the order of `web.members()`.
fn numbers(web: &Web, people: usize) -> Vec<usize> {
    let by_address: BTreeMap<ContractAddress, usize> =
        (0..people).map(|i| (person(i), i)).collect();
    web.members()
        .iter()
        .map(|member| by_address[member])
        .collect()
}

fn admitted_count(admitted: &[bool]) -> usize {
    admitted.iter().filter(|&&a| a).count()
}

/////////////////////// Finding the web ///////////////////////////////////////////////////////

// The members found, and their levels, are those of a plain breadth-first search, in thousands of
// random webs. The seed comes first, and levels never go down along the order members are found.
#[test]
fn the_web_is_everyone_within_reach() {
    let mut rng = Rng(0x5eed);
    for _ in 0..2_000 {
        let people = 1 + rng.below(80);
        let vouching: Vouching = (0..people)
            .map(|voucher| (voucher, some_of(&mut rng, voucher, 0..people)))
            .collect();
        let web = discover(&vouching);

        let found: BTreeMap<usize, u8> = numbers(&web, people)
            .into_iter()
            .zip(web.levels().iter().copied())
            .collect();
        assert_eq!(found, reference_levels(&vouching));
        assert_eq!(web.members()[0], person(0));
        assert!(web.levels().windows(2).all(|pair| pair[0] <= pair[1]));
    }
}

// However everyone vouches, the web holds at most `MAX_MEMBERS`, and reads the vouches of at most
// the 43 above the last level. Here everyone vouches for six people no one else does, all the way
// down, and past the last level too.
#[test]
fn the_web_holds_at_most_max_members() {
    let people = 2_000;
    let vouching: Vouching = (0..people)
        .map(|voucher| {
            let first = MAX_VOUCHES * voucher + 1;
            (voucher, (first..first + MAX_VOUCHES).collect())
        })
        .collect();
    let mut read = 0;
    let by_address: BTreeMap<ContractAddress, Vouches> = vouching
        .iter()
        .map(|(&voucher, named)| (person(voucher), named.iter().map(|&i| person(i)).collect()))
        .collect();
    let web = Web::discover(person(0), |member| {
        read += 1;
        by_address.get(member).cloned()
    });
    assert_eq!(web.len(), MAX_MEMBERS);
    assert_eq!(MAX_MEMBERS, 259);
    assert_eq!(read, 1 + 6 + 36);
    assert_eq!(
        web.levels().iter().filter(|&&level| level == 3).count(),
        216
    );
}

// Vouches for oneself are passed over.
#[test]
fn a_vouch_for_oneself_is_passed_over() {
    let vouching = Vouching::from([(0, vec![0, 1]), (1, vec![1, 0, 2])]);
    let web = discover(&vouching);
    assert_eq!(web.len(), 3);
    assert_eq!(web.vouches().collect::<Vec<_>>(), [(0, 1), (1, 0), (1, 2)]);
}

/////////////////////// Admitting members /////////////////////////////////////////////////////

// The capacities limit a chain of vouches: the seed passes on 3, the next member 2, and so on.
#[test]
fn a_chain_admits_as_far_as_its_capacities_reach() {
    let chain: Vouching = (0..10).map(|i| (i, vec![i + 1])).collect();
    let web = discover(&chain);
    assert_eq!(web.len(), LEVELS);
    assert_eq!(admitted_count(&web.admit(&[4, 3, 2, 1])), 4);
    // A seed that keeps everything for itself admits nobody else.
    assert_eq!(web.admit(&[1, 1, 1, 1]), [true, false, false, false]);
    // The second member can pass on only one unit, so the chain stops after the third.
    assert_eq!(web.admit(&[4, 2, 1, 1]), [true, true, true, false]);
}

// When capacity runs short, members nearer the seed are admitted first, and among members of one
// level, those named earlier. The seed can pass on 3: to the three it names first, and nobody at
// level 2, though they are vouched for.
#[test]
fn members_nearer_the_seed_are_admitted_first() {
    let vouching = Vouching::from([(0, vec![1, 2, 3, 4, 5]), (1, vec![6, 7]), (2, vec![8])]);
    let web = discover(&vouching);
    let admitted = web.admit(&[4, 4, 4, 1]);
    let admitted: Vec<ContractAddress> = web
        .members()
        .iter()
        .zip(&admitted)
        .filter(|(_, a)| **a)
        .map(|(m, _)| *m)
        .collect();
    assert_eq!(admitted, [person(0), person(1), person(2), person(3)]);
}

// The flow is a maximum: as many are admitted as the most trust the web can carry, by a plain,
// independent augmenting-path search. And the members admitted are ones it can carry trust to
// all at once. Thousands of random webs, at random capacities.
#[test]
fn the_flow_is_a_maximum() {
    let mut rng = Rng(0xf10);
    for _ in 0..1_000 {
        let people = 1 + rng.below(40);
        let vouching: Vouching = (0..people)
            .map(|voucher| (voucher, some_of(&mut rng, voucher, 0..people)))
            .collect();
        let web = discover(&vouching);
        let capacities = random_capacities(&mut rng);
        let admitted = web.admit(&capacities);
        let count = admitted_count(&admitted);
        assert_eq!(count, reference_max_flow(&web, &capacities, None));
        assert_eq!(
            reference_max_flow(&web, &capacities, Some(&admitted)),
            count
        );
        assert!(admitted[0]);
        assert!(count <= capacities[0] as usize);
    }
}

// Vouching for someone more never admits fewer: a new vouch can only add paths, or bring members
// nearer the seed, where capacities are larger.
#[test]
fn another_vouch_never_admits_fewer() {
    let mut rng = Rng(0xadd);
    for _ in 0..1_000 {
        let people = 2 + rng.below(40);
        let mut vouching: Vouching = (0..people)
            .map(|voucher| (voucher, some_of(&mut rng, voucher, 0..people)))
            .collect();
        let capacities = random_capacities(&mut rng);
        let before = admitted_count(&discover(&vouching).admit(&capacities));

        let voucher = rng.below(people);
        let named = rng.below(people);
        let list = vouching.get_mut(&voucher).unwrap();
        if named == voucher || list.contains(&named) || list.len() == MAX_VOUCHES {
            continue;
        }
        list.push(named);
        let after = admitted_count(&discover(&vouching).admit(&capacities));
        assert!(after >= before, "{after} < {before}");
    }
}

/////////////////////// Attack resistance /////////////////////////////////////////////////////

// Real people vouch among themselves; some of them, the confused, also vouch for fakes; and the
// fakes vouch for whomever they like, each other and real people both. However many fakes there
// are, the web admits no more of them than the confused can pass on: the sum of their capacities
// less one. And the fakes cost real members no more places than they take: against the same web
// with the fakes and every vouch for them taken out, the real members admitted are fewer by at
// most the fakes admitted. Thousands of random attacks, on random webs, at random capacities.
#[test]
fn fakes_get_no_more_than_their_vouchers_can_pass_on() {
    let mut rng = Rng(0xbad);
    let (mut attacks_that_got_fakes_in, mut attacks_that_cost_real_places) = (0, 0);
    for _ in 0..3_000 {
        let real = 1 + rng.below(40);
        let fakes = rng.below(120);
        let everyone = real + fakes;
        let mut vouching = Vouching::new();
        for voucher in 0..real {
            let mut named = some_of(&mut rng, voucher, 0..real);
            if fakes > 0 && rng.chance(15) {
                // Confused: swap some of their vouches for fakes.
                for _ in 0..1 + rng.below(3) {
                    let fake = real + rng.below(fakes);
                    if named.len() == MAX_VOUCHES {
                        named.remove(0);
                    }
                    if !named.contains(&fake) {
                        named.push(fake);
                    }
                }
            }
            vouching.insert(voucher, named);
        }
        for fake in real..everyone {
            vouching.insert(fake, some_of(&mut rng, fake, 0..everyone));
        }

        let web = discover(&vouching);
        let capacities = random_capacities(&mut rng);
        let admitted = web.admit(&capacities);
        let numbers = numbers(&web, everyone);
        let is_fake = |i: usize| numbers[i] >= real;

        let fakes_admitted = (0..web.len())
            .filter(|&i| admitted[i] && is_fake(i))
            .count();
        let mut confused: Vec<usize> = web
            .vouches()
            .filter(|&(from, to)| !is_fake(from) && is_fake(to))
            .map(|(from, _)| from)
            .collect();
        confused.dedup();
        let bound: u32 = confused
            .iter()
            .map(|&c| capacities[usize::from(web.levels()[c])] - 1)
            .sum();
        assert!(
            fakes_admitted as u32 <= bound,
            "{fakes_admitted} fakes admitted, past {bound}"
        );

        let without_fakes: Vouching = (0..real)
            .map(|voucher| {
                let named = vouching[&voucher].iter().copied().filter(|&n| n < real);
                (voucher, named.collect())
            })
            .collect();
        let real_without_fakes = admitted_count(&discover(&without_fakes).admit(&capacities));
        let real_admitted = admitted_count(&admitted) - fakes_admitted;
        assert!(
            real_admitted + fakes_admitted >= real_without_fakes,
            "{real_admitted} real members admitted, {real_without_fakes} without the fakes"
        );
        if fakes_admitted > 0 {
            attacks_that_got_fakes_in += 1;
        }
        if real_admitted < real_without_fakes {
            attacks_that_cost_real_places += 1;
        }
    }
    // Plenty of the attacks got some fakes in, and plenty cost real members places, so both
    // bounds were tested, not just met by default.
    println!(
        "{attacks_that_got_fakes_in} attacks got fakes in, {attacks_that_cost_real_places} cost \
         real members places"
    );
    assert!(attacks_that_got_fakes_in > 300);
    assert!(attacks_that_cost_real_places > 100);
}

// A fake can take a real member's place. The seed can pass on three units of trust: to Mallory,
// Alice, and through Alice to Carol. Once Mallory vouches for a fake, the search reaches the fake
// first, since the seed names Mallory first, and the fake takes the unit Carol had. The fakes
// still take no more than Mallory can pass on, and cost real members no more places than that.
#[test]
fn a_fake_can_take_a_real_members_place() {
    let (mallory, alice, carol, fake) = (1, 2, 3, 4);
    let mut vouching = Vouching::from([(0, vec![mallory, alice]), (alice, vec![carol])]);
    let capacities = [4, 3, 2, 1];
    let admitted_of = |vouching: &Vouching| {
        let web = discover(vouching);
        let numbers = numbers(&web, 5);
        let admitted = web.admit(&capacities);
        let mut who: Vec<usize> = (0..web.len())
            .filter(|&i| admitted[i])
            .map(|i| numbers[i])
            .collect();
        who.sort();
        who
    };
    assert_eq!(admitted_of(&vouching), [0, mallory, alice, carol]);

    vouching.insert(mallory, vec![fake]);
    assert_eq!(admitted_of(&vouching), [0, mallory, alice, fake]);
}

// The bound is tight: a swarm of fakes behind one confused member at level 1 takes everything
// that member can pass on, and no more, however large the swarm. The real members the seed names
// first are still admitted, since the seed has trust to spare.
#[test]
fn a_swarm_takes_all_its_voucher_can_pass_on() {
    // The seed (0) vouches for 1, 2 and 3. Member 3 is confused, and vouches for three fakes, 100
    // to 102. Every fake vouches for six more.
    let mut vouching = Vouching::from([
        (0, vec![1, 2, 3]),
        (1, vec![4, 5]),
        (3, vec![100, 101, 102]),
    ]);
    for fake in 100..400 {
        let first = 103 + MAX_VOUCHES * (fake - 100);
        vouching.insert(fake, (first..first + MAX_VOUCHES).collect());
    }
    let web = discover(&vouching);
    let capacities = [40, 6, 3, 1];
    let admitted = web.admit(&capacities);
    let numbers = numbers(&web, 2_500);
    let fakes = (0..web.len())
        .filter(|&i| admitted[i] && numbers[i] >= 100)
        .count();
    assert_eq!(fakes, capacities[1] as usize - 1);
    for real in 0..=5 {
        let at = numbers.iter().position(|&n| n == real).unwrap();
        assert!(admitted[at], "{real}");
    }
}
