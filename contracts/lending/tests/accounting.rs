use lending::accounting::*;
use thruput_sdk::Named;
use thruput_sdk::{ContractAddress, TestEnvironment};

// The SDK's wide multiply/divide uses a host syscall.
fn check(f: fn()) {
    TestEnvironment::no_cost()
        .transact(|tx| tx.call(&ContractAddress::named("math")).run(f))
        .assert_success();
}

#[test]
fn utilization_prices_only_the_elapsed_interval() {
    check(|| {
        let start = Index {
            value: ONE,
            seconds: 0,
        };
        let units = start.borrow(100_000);
        for (cash, rate) in [(0, 2000), (100_000, 1100), (300_000, 650)] {
            let end = start.accrue(u64::try_from(YEAR).unwrap(), cash, units);
            assert_eq!(end.debt(units), 100_000 + 10 * rate);
            assert_eq!(end.accrue(u64::try_from(YEAR).unwrap(), 0, units), end);
        }
    });
}

#[test]
fn rounding_never_overstates_receivables() {
    check(|| {
        for value in [ONE, ONE + 1, ONE * 11 / 10, ONE * 257] {
            let index = Index { value, seconds: 0 };
            for amount in 1..100 {
                let units = index.borrow(amount);
                assert_eq!(index.book(units), amount);
                assert!((amount..=amount + 1).contains(&index.debt(units)));
                let (paid, burned) = index.repay(units, amount / 2);
                assert!(index.book(units - burned) + paid >= amount);
                assert_eq!(index.repay(units, u128::MAX), (index.debt(units), units));
            }
        }
        assert_eq!(mul_div_ceil(u128::MAX, u128::MAX, u128::MAX), u128::MAX);
    });
}
