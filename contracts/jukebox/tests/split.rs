use jukebox::MAX_ARTISTS;
use jukebox::split::share;

// Split `fee` over `counts`, in order, as a settlement does.
fn split(fee: u64, counts: &[u32]) -> Vec<u64> {
    let total = counts.iter().sum();
    let mut before = 0;
    counts
        .iter()
        .map(|&count| {
            let after = before + count;
            let part = share(fee, before, after, total);
            before = after;
            part
        })
        .collect()
}

// Whatever the fee and the counts, the parts add up to the fee, and each is within a unit of its
// exact share.
#[test]
fn parts_add_up_to_the_fee_and_each_is_within_a_unit() {
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..10_000 {
        let fee = match next() % 3 {
            0 => next() % 100,
            1 => next() % 1_000_000_000,
            _ => next(),
        };
        let artists = 1 + next() % u64::from(MAX_ARTISTS);
        // Up to 2^32 / MAX_ARTISTS plays an artist, so the total fits a `u32`.
        let counts: Vec<u32> = (0..artists)
            .map(|_| u32::try_from(next() % (u64::from(u32::MAX / MAX_ARTISTS))).unwrap())
            .collect();
        if counts.iter().all(|&c| c == 0) {
            continue;
        }
        let total: u32 = counts.iter().sum();
        let parts = split(fee, &counts);
        assert_eq!(
            parts.iter().map(|&p| u128::from(p)).sum::<u128>(),
            u128::from(fee)
        );
        for (&part, &count) in parts.iter().zip(&counts) {
            // `part` is within a unit of `fee * count / total`: |part * total - fee * count| < total.
            let exact = u128::from(fee) * u128::from(count);
            assert!((u128::from(part) * u128::from(total)).abs_diff(exact) < u128::from(total));
        }
    }
}
