//! Real transactions sharing one block-start snapshot. No threads or node required.
use super::common::*;
use std::time::Instant;

fn users(n: u8) -> Vec<ContractAddress> {
    (0..n).map(|i| ContractAddress::new([10 + i; 32])).collect()
}

// Keep time fixed so one atom is exactly ONE shares. This independent ledger
// needs only integer additions. Compare both commit orders after every block.
fn mixed(reverse: bool) {
    let t = Test::new(false, 8);
    let mut owners = users(8);
    t.fund(&owners);
    for &owner in &owners {
        t.tx(owner, |_, c| {
            c.supply(2000, 0);
            c.pledge(0, 1000);
        })
        .assert_success();
    }
    t.block(START);
    for &owner in &owners {
        t.tx(owner, |_, c| c.borrow(1000)).assert_success();
    }
    t.block(START);
    if reverse {
        owners.reverse();
    }
    let mut seed = 12345u32;
    let mut deposits = [2000u128; 8];
    let mut debt = [1000u128; 8];
    for round in 0..16 {
        let amounts: [u128; 8] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            u128::from(1 + seed % 100)
        });
        for (j, &owner) in owners.iter().enumerate() {
            let i = if reverse { 7 - j } else { j };
            let n = amounts[i];
            let op = (i + round) % 4;
            t.tx(owner, |_, c| match op {
                0 => assert_eq!(c.supply(n, 0), n * ONE),
                1 => assert_eq!(c.withdraw(n * ONE, 0), n),
                2 => c.borrow(n),
                _ => assert_eq!(c.repay(n), n),
            })
            .assert_success();
            match op {
                0 => deposits[i] += n,
                1 => deposits[i] -= n,
                2 => debt[i] += n,
                _ => debt[i] -= n,
            }
        }
        t.block(START);
        t.tx(ADMIN, |s, c| {
            let m = c.market();
            assert_eq!(m.assets(), deposits.iter().sum::<u128>());
            assert_eq!(m.debt, debt.iter().sum::<u128>());
            assert_eq!(m.shares, m.assets() * ONE);
            assert_eq!(s.tokens[0].client().get_balance_of(&s.pool), m.cash as i128);
            for (i, who) in users(8).iter().enumerate() {
                let p = c.position(who);
                assert_eq!((p.shares, p.units), (deposits[i] * ONE, debt[i] * ONE));
                assert_eq!(
                    s.tokens[0].client().get_balance_of(who),
                    (1_000_000 + debt[i] - deposits[i]) as i128
                );
            }
        })
        .assert_success();
    }
}

#[test]
fn mixed_blocks_match_the_same_ledger_in_both_orders() {
    mixed(false);
    mixed(true);
}

fn storm(guest: bool, n: u8, serial: bool) {
    let t = Test::new(guest, u32::from(n) + 1);
    let owners = users(n);
    t.fund(&owners);
    t.fund(&[ALICE, CAROL]);
    let total = u128::from(n) * 6300;
    t.tx(ALICE, |_, c| {
        c.supply(total, 0);
    })
    .assert_success();
    for &who in &owners {
        t.tx(who, |_, c| c.pledge(0, 1000)).assert_success();
    }
    t.block(START);
    for &who in &owners {
        t.tx(who, |_, c| c.borrow(6300)).assert_success();
    }
    t.block(START);
    t.tx(ADMIN, |s, _| s.price(1, 7_500_000, START))
        .assert_success();
    t.block(START);
    let start = Instant::now();
    let mut committed = 0u128;
    let mut gas = 0u64;
    let mut peak = 0;
    for who in &owners {
        let s = t.setup;
        let r = t.env.transact(|tx| {
            tx.call(&CAROL).run(|| {
                let before = stats::gas_remaining();
                let fill = s.pool.client().liquidate(who, 0, 3000, 420);
                assert_eq!(fill.seized, 420);
                let used = before - stats::gas_remaining();
                if serial {
                    s.serialize(fill.paid);
                }
                used
            })
        });
        gas += r.assert_return_as::<u64>();
        for record in r.rv32_stack_usage_records() {
            peak = peak.max(record.bytes_used().unwrap_or(0));
        }
        if r.is_success() {
            committed += 1;
        } else {
            r.assert_commit_failed_nondeterministically();
        }
    }
    println!(
        "exclusive={serial} guest={guest} committed={committed}/{n} elapsed={:?} gas_per_attempt={} peak_stack={peak}",
        start.elapsed(),
        gas / u64::from(n)
    );
    assert_eq!(committed, if serial { 1 } else { n.into() });
    t.block(START);
    t.tx(ADMIN, |s, c| {
        let m = c.market();
        assert_eq!(m.cash, 3000 * committed);
        assert_eq!(m.assets(), total);
        assert_eq!(s.tokens[0].client().get_balance_of(&s.pool), m.cash as i128);
        assert_eq!(
            s.tokens[1].client().get_balance_of(&CAROL),
            1_000_000 + 420 * committed as i128
        );
    })
    .assert_success();
}

#[test]
fn independent_liquidations_share_one_liquidator() {
    storm(false, 8, true);
    storm(false, 8, false);
}

#[test]
#[ignore = "requires thruput build -p lending"]
fn guest_storm() {
    storm(true, 64, true);
    storm(true, 64, false);
}
