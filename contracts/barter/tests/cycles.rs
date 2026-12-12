//! Top trading cycles on its own, away from the contract: who gets whose lot, and the three
//! properties that make it safe to run where anyone can see, and enter, the market.

use barter::cycles::{MAX_WANTS, NOBODY, Ranking, top_trading_cycles};

// A ranking from a list of indices, best first.
fn ranking(wants: &[u16]) -> Ranking {
    let mut ranking = [NOBODY; MAX_WANTS];
    ranking[..wants.len()].copy_from_slice(wants);
    ranking
}

fn run(rankings: &[&[u16]]) -> Vec<u16> {
    let rankings: Vec<_> = rankings.iter().map(|wants| ranking(wants)).collect();
    top_trading_cycles(&rankings)
}

// Where `got` comes in `trader`'s ranking: 0 for their favourite, and one past their last
// choice for their own lot, which comes after everything they ranked.
fn place(ranking: &Ranking, trader: usize, got: u16) -> usize {
    let ranked = ranking.iter().take_while(|&&w| w != NOBODY).count();
    if got as usize == trader {
        return ranked;
    }
    ranking[..ranked]
        .iter()
        .position(|&w| w == got)
        .expect("a trader only gets a lot they ranked, or their own")
}

// Alice wants Bob's lot, Bob wants Carol's, and Carol wants Alice's. No two of them would swap,
// so no market of pairwise trades clears this; the cycle does.
#[test]
fn three_traders_swap_round_a_cycle() {
    assert_eq!(run(&[&[1], &[2], &[0]]), vec![1, 2, 0]);
}

// Alice and Bob swap with each other. Carol wants Alice's lot, but it is gone, so she keeps her
// own; Dan ranks nothing, so he keeps his.
#[test]
fn a_trader_whose_wants_are_gone_keeps_their_lot() {
    assert_eq!(run(&[&[1], &[0], &[0], &[]]), vec![1, 0, 2, 3]);
    assert_eq!(run(&[&[1], &[0], &[0, 1]]), vec![1, 0, 2]);
}

// Several traders want the same lot, and it goes to the one in a cycle with its owner. The others
// move down their rankings to what is left.
#[test]
fn a_lot_many_want_goes_round_one_cycle() {
    // Everyone wants Alice's lot. Alice wants Carol's. Bob takes his second choice, Dan's, and Dan
    // wants Bob's.
    let gets = run(&[&[2], &[0, 3], &[0], &[0, 1]]);
    assert_eq!(gets, vec![2, 3, 0, 1]);
}

// Cycles are found one after another: removing one lets the next form. Alice and Bob each want
// the other's lot most; Carol wants Alice's, then Dan's; Dan wants Carol's. Alice and Bob swap
// first, and that leaves Carol and Dan to swap.
#[test]
fn removing_a_cycle_opens_the_next() {
    assert_eq!(run(&[&[1], &[0], &[0, 3], &[2]]), vec![1, 0, 3, 2]);
}

// A long chain closing into one cycle: each trader wants the next one's lot.
#[test]
fn the_largest_cycle_goes_all_the_way_round() {
    let n = 255usize;
    let rankings: Vec<Ranking> = (0..n).map(|i| ranking(&[((i + 1) % n) as u16])).collect();
    let gets = top_trading_cycles(&rankings);
    for (i, got) in gets.iter().enumerate() {
        assert_eq!(*got as usize, (i + 1) % n);
    }
}

// A small deterministic generator, so these tests need no dependency.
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
}

// A random ranking for `trader` among `n`: some of the others, in a random order.
fn random_ranking(rng: &mut Rng, n: usize, trader: usize) -> Ranking {
    let mut others: Vec<u16> = (0..n as u16).filter(|&j| j as usize != trader).collect();
    for i in (1..others.len()).rev() {
        others.swap(i, rng.below(i + 1));
    }
    others.truncate(rng.below(others.len().min(MAX_WANTS) + 1));
    ranking(&others)
}

fn random_market(rng: &mut Rng, n: usize) -> Vec<Ranking> {
    (0..n).map(|i| random_ranking(rng, n, i)).collect()
}

// Every ranking a trader could send: each ordered choice of others, up to MAX_WANTS long.
fn every_ranking(n: usize, trader: usize) -> Vec<Ranking> {
    let others: Vec<u16> = (0..n as u16).filter(|&j| j as usize != trader).collect();
    let mut all = vec![Vec::new()];
    let mut frontier = vec![Vec::<u16>::new()];
    for _ in 0..others.len().min(MAX_WANTS) {
        let mut longer = Vec::new();
        for prefix in &frontier {
            for &o in &others {
                if !prefix.contains(&o) {
                    let mut next = prefix.clone();
                    next.push(o);
                    longer.push(next);
                }
            }
        }
        all.extend(longer.iter().cloned());
        frontier = longer;
    }
    all.iter().map(|wants| ranking(wants)).collect()
}

// Each trader gets exactly one lot, and every lot goes to exactly one trader. And nobody leaves
// with a lot they like less than their own: what they get is something they ranked, or their own.
#[test]
fn everyone_gets_one_lot_and_nobody_leaves_worse_off() {
    let mut rng = Rng(0x5eed);
    for _ in 0..2_000 {
        let n = 1 + rng.below(40);
        let market = random_market(&mut rng, n);
        let gets = top_trading_cycles(&market);

        let mut taken = vec![false; n];
        for (trader, &got) in gets.iter().enumerate() {
            assert!(!taken[got as usize], "lot {got} went to two traders");
            taken[got as usize] = true;
            // `place` panics if the lot is neither ranked nor the trader's own.
            place(&market[trader], trader, got);
        }
    }
}

// No lie pays. For every trader in many small markets, and every ranking that trader could send
// instead of their true one, the lie gets them nothing they like better than the truth does.
//
// This is why rankings can be public. A trader who has seen everyone else's ranking still has no
// better one to send than what they want.
#[test]
fn no_lie_gets_a_trader_a_better_lot() {
    let mut rng = Rng(0xba57e5);
    for _ in 0..300 {
        let n = 2 + rng.below(4);
        let truth = random_market(&mut rng, n);
        let honest = top_trading_cycles(&truth);

        for liar in 0..n {
            let deserved = place(&truth[liar], liar, honest[liar]);
            for lie in every_ranking(n, liar) {
                let mut market = truth.clone();
                market[liar] = lie;
                let got = top_trading_cycles(&market)[liar];
                // Judged by the liar's true ranking. A lot they did not truly rank is worse than
                // their own, which is one past the end.
                let truly = truth[liar]
                    .iter()
                    .take_while(|&&w| w != NOBODY)
                    .position(|&w| w == got);
                let ranked = truth[liar].iter().take_while(|&&w| w != NOBODY).count();
                let got_place = match truly {
                    Some(p) => p,
                    None if got as usize == liar => ranked,
                    None => ranked + 1,
                };
                assert!(
                    got_place >= deserved,
                    "trader {liar} did better by lying in {truth:?}"
                );
            }
        }
    }
}

// Every permutation of 0..n.
fn permutations(n: usize) -> Vec<Vec<u16>> {
    if n == 0 {
        return vec![vec![]];
    }
    let mut all = Vec::new();
    for shorter in permutations(n - 1) {
        for at in 0..n {
            let mut p = shorter.clone();
            p.insert(at, (n - 1) as u16);
            all.push(p);
        }
    }
    all
}

// Nothing is left on the table. No other way of handing out the lots -- among all of them, not
// just the ones made of cycles -- leaves every trader at least as happy and one happier.
#[test]
fn no_other_assignment_makes_someone_better_off_for_free() {
    let mut rng = Rng(0xc0ffee);
    for _ in 0..300 {
        let n = 2 + rng.below(5);
        let market = random_market(&mut rng, n);
        let gets = top_trading_cycles(&market);
        let ranked = |t: usize| market[t].iter().take_while(|&&w| w != NOBODY).count();
        // Unranked lots other than one's own are worst of all.
        let happiness = |t: usize, got: u16| {
            let r = ranked(t);
            match market[t][..r].iter().position(|&w| w == got) {
                Some(p) => p,
                None if got as usize == t => r,
                None => r + 1,
            }
        };

        for other in permutations(n) {
            let all_as_happy = (0..n).all(|t| happiness(t, other[t]) <= happiness(t, gets[t]));
            let one_happier = (0..n).any(|t| happiness(t, other[t]) < happiness(t, gets[t]));
            assert!(
                !(all_as_happy && one_happier),
                "{other:?} beats {gets:?} in {market:?}"
            );
        }
    }
}
