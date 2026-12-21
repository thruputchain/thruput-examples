use prediction_market_batch::{
    Book, PAR,
    Side::{No, Yes},
    clear,
};
use thruput_sdk::{ContractAddress, TestEnvironment};

fn book(bids: &[u32]) -> Book {
    let mut levels = [0; PAR as usize + 1];
    for &p in bids {
        levels[p as usize] += 1;
    }
    levels
}

fn check_price(y: &[u32], n: &[u32]) {
    let q = y
        .iter()
        .zip(n)
        .take_while(|(a, b)| **a + **b >= PAR)
        .count();
    let c = clear(&mut book(y), &mut book(n));
    assert_eq!(c.pairs, q as i128);
    let price = (q > 0).then(|| {
        let low = (PAR - n[q - 1]).max(y.get(q).copied().unwrap_or(1));
        let high = y[q - 1].min(PAR - n.get(q).copied().unwrap_or(1));
        (low + high).div_ceil(2)
    });
    assert_eq!(c.yes_price, price);
}

#[test]
fn price_matches_sorted_units() {
    let mut books = vec![vec![]];
    for _ in 0..4 {
        for b in books.clone() {
            for p in [1, 30, 38, 39, 40, 50, 60, 62, 70, 99] {
                if b.last().is_none_or(|&last| p <= last) {
                    let mut next = b.clone();
                    next.push(p);
                    books.push(next);
                }
            }
        }
        books.sort();
        books.dedup();
    }
    for y in &books {
        for n in &books {
            check_price(y, n);
        }
    }
    let mut random = std::iter::successors(Some(274u32), |seed| {
        Some(seed.wrapping_mul(1664525).wrapping_add(1013904223))
    })
    .map(|x| x >> 16);
    let mut bids = || {
        let len = random.next().unwrap() as usize % 128;
        let mut prices: Vec<_> = random
            .by_ref()
            .take(len)
            .map(|x| 1 + x % (PAR - 1))
            .collect();
        prices.sort_unstable_by(|a, b| b.cmp(a));
        prices
    };
    for _ in 0..10_000 {
        check_price(&bids(), &bids());
    }
}

#[test]
fn no_volume_and_zero_at_the_boundary() {
    let c = clear(&mut book(&[70, 60]), &mut book(&[40, 39]));
    assert_eq!((c.pairs, c.yes_price), (1, Some(61)));
    assert_eq!(c.settle(No, 39, 1).refund, 39);
    assert_eq!(c.settle(No, 40, 1).win, 100);
    for n in [vec![], vec![39]] {
        let c = clear(&mut book(&[60]), &mut book(&n));
        assert_eq!(c.yes_price, None);
        assert_eq!(c.settle(Yes, 60, 1).refund, 60);
    }
}

#[test]
fn fractional_cash_flows() {
    let env = TestEnvironment::new(None);
    env.transact(|tx| {
        tx.call(&ContractAddress::new([1; 32])).run(|| {
            for (p, total, available, sizes) in [
                (60, 10, 7, &[2, 3, 5][..]),
                (99, 1000, 1, &[1, 999]),
                (38, 13, 7, &[1, 5, 7]),
                (51, 19, 3, &[5, 7, 7]),
            ] {
                for side in [Yes, No] {
                    let mut long = book(&[]);
                    let mut short = book(&[]);
                    long[p as usize] = total;
                    short[(PAR - p) as usize] = available;
                    let c = if side == Yes {
                        clear(&mut long, &mut short)
                    } else {
                        clear(&mut short, &mut long)
                    };
                    for &q in sizes {
                        let s = c.settle(side, p, q);
                        assert_eq!((s.numerator, s.denominator), (available, total));
                        for (d, credit) in [(0, 0), (50, s.void), (100, s.win)] {
                            let exact = q * (i128::from(p) * (total - available) + d * available);
                            assert_eq!(s.refund + credit, exact / total);
                        }
                    }
                }
            }
            let q = i128::MAX / 200;
            let mut yes = book(&[]);
            let mut no = book(&[]);
            yes[50] = 2 * q;
            no[50] = q;
            let c = clear(&mut yes, &mut no);
            assert_eq!(c.settle(Yes, 50, 2 * q).win, 100 * q);
        })
    })
    .assert_success();
}
