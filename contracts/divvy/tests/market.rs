//! The market on its own, off chain: worked examples, the fairness it promises, and agreement
//! with an independent floating-point version on random markets.

use divvy::market::{MAX_BUYERS, MAX_GOODS, Market, ONE, PPM, ROUNDS, Values};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::{ContractAddress, Named, TestEnvironment};

// Run `f` in a call frame, where the host answers the 128-bit multiply-divides, and return what it
// returns.
fn within<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    let env = TestEnvironment::no_cost();
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("tester"))
            .run(AssertUnwindSafe(move || {
                *sink.lock().unwrap() = Some(f());
            }))
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

// A buyer: their shares, and their value for each good.
type Buyer = (u32, Vec<u32>);

// What clearing a market found: the rounds it ran, each buyer's fraction of each good, the worst
// envy, and the worst share.
#[derive(Debug, Clone)]
struct Cleared {
    rounds: u32,
    fractions: Vec<Vec<u64>>,
    envy: u64,
    share: u64,
}

fn values(row: &[u32]) -> Values {
    let mut values = [0; MAX_GOODS];
    values[..row.len()].copy_from_slice(row);
    values
}

fn clear_market(goods: usize, buyers: &[Buyer]) -> Cleared {
    let mut market = Market::new(goods);
    for (shares, row) in buyers {
        market.add(*shares, &values(row));
    }
    let rounds = market.clear();
    let fractions = (0..buyers.len())
        .map(|buyer| {
            (0..goods)
                .map(|good| market.fraction(buyer, good))
                .collect()
        })
        .collect();
    Cleared {
        rounds,
        fractions,
        envy: market.worst_envy_ppm(),
        share: market.worst_share_ppm(),
    }
}

// Clear each of `markets`, in one call frame.
fn clear_all(markets: &[(usize, Vec<Buyer>)]) -> Vec<Cleared> {
    let markets = markets.to_vec();
    within(move || {
        markets
            .iter()
            .map(|(goods, buyers)| clear_market(*goods, buyers))
            .collect()
    })
}

fn clear(goods: usize, buyers: &[Buyer]) -> Cleared {
    clear_all(&[(goods, buyers.to_vec())]).remove(0)
}

// A fraction as a float, for comparing with the reference.
fn real(fraction: u64) -> f64 {
    fraction as f64 / ONE as f64
}

/////////////////////// Worked examples ///////////////////////////////////////////////////////////

// Alice values token A three times as much as B, and Bob the other way round. Pro-rata gives each
// half of each, worth 2 of their 4. The market gives Alice all of A and Bob all of B, worth 3 to
// each, and stops once the bids stop moving.
#[test]
fn two_members_who_want_different_tokens_each_get_theirs() {
    let cleared = clear(2, &[(1, vec![3, 1]), (1, vec![1, 3])]);
    assert_eq!(cleared.fractions, [[ONE, 0], [0, ONE]]);
    assert!(cleared.rounds < 100, "{}", cleared.rounds);
    assert_eq!(cleared.envy, 0);
    assert_eq!(cleared.share, 3 * PPM / 2);
}

// Everybody values the tokens alike. Then nothing beats pro-rata: the market gives each buyer
// their shares' part of every token. Rounding moves the bids once, and then they stop.
#[test]
fn members_who_agree_split_pro_rata() {
    let report = vec![5, 3, 2];
    let cleared = clear(3, &[(1, report.clone()), (2, report.clone()), (5, report)]);
    assert_eq!(cleared.rounds, 2);
    for (fractions, shares) in cleared.fractions.iter().zip([1, 2, 5]) {
        for fraction in fractions {
            assert!(fraction.abs_diff(shares * ONE / 8) <= 1, "{fractions:?}");
        }
    }
    assert_eq!(cleared.envy, 0);
    assert!(cleared.share.abs_diff(PPM) <= 1, "{}", cleared.share);
}

// Bob values both tokens alike, and Alice prefers A. At the equilibrium both cost one share, Alice
// buys all of A, and Bob, who does not mind which, all of B. A tie like Bob's is the slow case
// for proportional response: here the rounds run out a hair from it.
#[test]
fn an_indifferent_member_takes_what_the_other_does_not_want() {
    let cleared = clear(2, &[(1, vec![2, 1]), (1, vec![1, 1])]);
    assert_eq!(cleared.rounds, ROUNDS);
    let [alice, bob] = [&cleared.fractions[0], &cleared.fractions[1]];
    assert!(
        real(alice[0]) > 0.999 && real(bob[1]) > 0.999,
        "{alice:?} {bob:?}"
    );
    assert!(cleared.envy < 1_000, "{}", cleared.envy);
    assert!(cleared.share > PPM - 1_000, "{}", cleared.share);
}

// A token nobody values has no price, and the market gives it to nobody: the contract splits it
// pro-rata. A buyer gets none of a token they value at zero.
#[test]
fn a_token_nobody_values_has_no_price() {
    let within_one = |goods: usize, buyers: Vec<Buyer>| {
        within(move || {
            let mut market = Market::new(goods);
            for (shares, row) in &buyers {
                market.add(*shares, &values(row));
            }
            market.clear();
            let prices: Vec<u128> = (0..goods).map(|good| market.price(good)).collect();
            let fractions: Vec<Vec<u64>> = (0..buyers.len())
                .map(|buyer| {
                    (0..goods)
                        .map(|good| market.fraction(buyer, good))
                        .collect()
                })
                .collect();
            (prices, fractions)
        })
    };
    let (prices, fractions) = within_one(3, vec![(1, vec![1, 0, 0]), (1, vec![1, 1, 0])]);
    assert!(prices[0] > 0 && prices[1] > 0);
    assert_eq!(prices[2], 0);
    assert_eq!(fractions[0][1], 0);
    assert_eq!(fractions[0][2], 0);
    assert_eq!(fractions[1][2], 0);
    // Alice wants only A, so she gets most of it; Bob gets all of B, which only he values.
    assert_eq!(fractions[1][1], ONE);
    assert!(real(fractions[0][0]) > 0.99, "{fractions:?}");
}

// A buyer alone gets the whole of every token they value.
#[test]
fn a_lone_buyer_takes_what_they_value() {
    let cleared = clear(3, &[(7, vec![0, 4, 9])]);
    assert_eq!(cleared.fractions, [[0, ONE, ONE]]);
    assert_eq!(cleared.envy, 0);
    assert_eq!(cleared.share, PPM);
}

// Only the ratios of a report matter: scaling one buyer's values changes nothing, to the unit.
#[test]
fn only_the_ratios_of_a_report_matter() {
    let base: Vec<Buyer> = vec![
        (3, vec![10, 20, 30]),
        (1, vec![7, 1, 4]),
        (2, vec![0, 9, 2]),
    ];
    let mut scaled = base.clone();
    scaled[1].1 = scaled[1].1.iter().map(|v| v * 1_000_000).collect();
    let both = clear_all(&[(3, base), (3, scaled)]);
    assert_eq!(both[0].fractions, both[1].fractions);
    assert_eq!(both[0].rounds, both[1].rounds);
}

// The widest numbers fit: 32 buyers, 8 goods, every share and every value the largest a `u32`
// holds, or the smallest, side by side.
#[test]
fn the_widest_numbers_fit() {
    let mut buyers: Vec<Buyer> = Vec::new();
    for i in 0..MAX_BUYERS {
        let shares = if i % 2 == 0 { u32::MAX } else { 1 };
        let row = (0..MAX_GOODS)
            .map(|good| if (i + good) % 3 == 0 { 1 } else { u32::MAX })
            .collect();
        buyers.push((shares, row));
    }
    let cleared = clear(MAX_GOODS, &buyers);
    for good in 0..MAX_GOODS {
        let sold: u64 = cleared.fractions.iter().map(|row| row[good]).sum();
        assert!(sold <= ONE && sold >= ONE - MAX_BUYERS as u64, "{sold}");
    }
    assert!(cleared.share > PPM - 1_000, "{}", cleared.share);
}

/////////////////////// Random markets ////////////////////////////////////////////////////////////

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

// A random market: 2 to 32 buyers and 1 to 8 goods. Every value is from 0 to a million, and about
// a third are zero; shares are equal in half the markets, and 1 to 1,000 in the others.
fn random_market(rng: &mut Rng) -> (usize, Vec<Buyer>) {
    let goods = 1 + rng.below(MAX_GOODS as u64) as usize;
    let buyers = 2 + rng.below(MAX_BUYERS as u64 - 1) as usize;
    let equal = rng.below(2) == 0;
    let market = (0..buyers)
        .map(|_| {
            let shares = if equal {
                1
            } else {
                1 + rng.below(1_000) as u32
            };
            let mut row: Vec<u32> = (0..goods)
                .map(|_| match rng.below(3) {
                    0 => 0,
                    _ => rng.below(1_000_001) as u32,
                })
                .collect();
            if row.iter().all(|v| *v == 0) {
                row[rng.below(goods as u64) as usize] = 1;
            }
            (shares, row)
        })
        .collect();
    (goods, market)
}

// The equilibrium in floating point, by proportional response run twenty times as long as the
// contract runs it: each buyer's value for their goods, over their value for everything.
fn reference(goods: usize, buyers: &[Buyer]) -> Vec<f64> {
    let mut bids = [[0f64; MAX_GOODS]; MAX_BUYERS];
    for (i, (shares, row)) in buyers.iter().enumerate() {
        let total: f64 = row.iter().map(|v| *v as f64).sum();
        for g in 0..goods {
            bids[i][g] = *shares as f64 * row[g] as f64 / total;
        }
    }
    let mut prices = [0f64; MAX_GOODS];
    for _ in 0..20 * ROUNDS {
        for (g, price) in prices[..goods].iter_mut().enumerate() {
            *price = bids[..buyers.len()].iter().map(|row| row[g]).sum();
        }
        for (i, (shares, row)) in buyers.iter().enumerate() {
            let mut weights = [0f64; MAX_GOODS];
            for g in 0..goods {
                if bids[i][g] > 0.0 {
                    weights[g] = row[g] as f64 * bids[i][g] / prices[g];
                }
            }
            let total: f64 = weights.iter().sum();
            for g in 0..goods {
                bids[i][g] = *shares as f64 * weights[g] / total;
            }
        }
    }
    for (g, price) in prices[..goods].iter_mut().enumerate() {
        *price = bids[..buyers.len()].iter().map(|row| row[g]).sum();
    }
    buyers
        .iter()
        .enumerate()
        .map(|(i, (_, row))| {
            let everything: f64 = row.iter().map(|v| *v as f64).sum();
            let own: f64 = (0..goods)
                .filter(|g| bids[i][*g] > 0.0)
                .map(|g| row[g] as f64 * bids[i][g] / prices[g])
                .sum();
            own / everything
        })
        .collect()
}

// On 30 random markets, the market sells every good with a buyer exactly but for rounding, and
// gives each buyer what the floating-point equilibrium gives them, to within a part in a thousand
// of everything. Most end with no envy at all, and none with more than 0.1%; nobody gets less
// than 99.9% of a pro-rata share.
const MARKETS: usize = 30;

#[test]
fn it_finds_the_equilibrium_of_random_markets() {
    let mut rng = Rng(0x5eed_d177);
    let markets: Vec<_> = (0..MARKETS).map(|_| random_market(&mut rng)).collect();
    let cleared = clear_all(&markets);

    let mut worst_envy = 0;
    let mut worst_share = u64::MAX;
    for ((goods, buyers), cleared) in markets.iter().zip(&cleared) {
        for good in 0..*goods {
            let sold: u64 = cleared.fractions.iter().map(|row| row[good]).sum();
            let valued = buyers.iter().any(|(_, row)| row[good] > 0);
            if valued {
                assert!(sold <= ONE && sold >= ONE - buyers.len() as u64, "{sold}");
            } else {
                assert_eq!(sold, 0);
            }
        }
        let expected = reference(*goods, buyers);
        for (i, (_, row)) in buyers.iter().enumerate() {
            let everything: f64 = row.iter().map(|v| *v as f64).sum();
            let got: f64 = (0..*goods)
                .map(|g| row[g] as f64 * real(cleared.fractions[i][g]))
                .sum::<f64>()
                / everything;
            assert!((got - expected[i]).abs() < 1e-3, "{got} {}", expected[i]);
        }
        worst_envy = worst_envy.max(cleared.envy);
        worst_share = worst_share.min(cleared.share);
    }
    assert!(worst_envy < 1_000, "{worst_envy}");
    assert!(worst_share > PPM - 1_000, "{worst_share}");
}
