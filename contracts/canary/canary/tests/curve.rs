//! The curve checks, the arithmetic against an independent one, and the Ristretto255 helpers.

mod common;

use canary::curve::*;
use canary::ristretto;
use common::*;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// Run `f` in a call frame, where the host answers `mul_mod`, SHA-256 and the Ristretto255 sums,
// and return what it returns.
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

fn check(curve: Curve) -> Result<(), Weakness> {
    within(move || curve.check())
}

fn seed(name: &str) -> SHA256Hash {
    within({
        let name = name.to_owned();
        move || crypto::sha256(name.as_bytes())
    })
}

/////////////////////// Sound curves ///////////////////////////////////////////////////////////

#[test]
fn the_ladder_and_the_standard_curves_are_sound() {
    for curve in [
        ladder_32(),
        ladder_36(),
        ladder_40(),
        ladder_64(),
        ladder_128(),
        ladder_256(),
        minus_three_64(),
        secp256k1(),
        p256(),
    ] {
        assert_eq!(check(curve), Ok(()), "{curve:?}");
    }
    assert_eq!(ladder_32().bits(), 32);
    assert_eq!(secp256k1().bits(), 256);
}

#[test]
fn a_hashed_point_is_on_its_curve_and_depends_on_the_seed() {
    for curve in [ladder_32(), ladder_128(), secp256k1(), p256()] {
        let (one, two) = (seed("one"), seed("two"));
        let (a, b) = within(move || {
            (
                curve.hash_to_point(&one).unwrap(),
                curve.hash_to_point(&two).unwrap(),
            )
        });
        assert!(within(move || curve.contains(&a) && curve.contains(&b)));
        assert_ne!(a, b);
    }
}

// The contract multiplies in Jacobian coordinates; the reference in affine ones, inverting at
// every step. They agree on every logarithm tried, and the contract accepts no other.
#[test]
fn the_contract_finds_the_logarithms_the_reference_does() {
    for curve in [ladder_32(), ladder_64(), minus_three_64()] {
        let small = Small::of(&curve);
        let mut k: u128 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..12 {
            k = (k
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407))
                % small.n;
            let (x, y) = small.times(k, Some(small.g)).unwrap();
            let point = Point {
                x: U256::from(x),
                y: U256::from(y),
            };
            let (log, next) = (U256::from(k), U256::from((k + 1) % small.n));
            assert!(within(move || curve.is_log(log, &point)), "k = {k}");
            assert!(!within(move || curve.is_log(next, &point)));
        }
        // n - 1 is the logarithm of -g, and n itself of nothing: the identity is no point.
        let minus_g = Point {
            x: curve.g.x,
            y: curve.p - curve.g.y,
        };
        let (n, n_minus_one) = (curve.n, curve.n - U256::ONE);
        assert!(within(move || curve.is_log(n_minus_one, &minus_g)));
        assert!(!within(move || curve.is_log(n, &curve.g)));
        assert!(!within(move || curve.is_log(U256::ZERO, &curve.g)));
    }
}

/////////////////////// Weak curves ////////////////////////////////////////////////////////////

// `curve` with `change` made to it.
fn with(curve: Curve, change: impl FnOnce(&mut Curve)) -> Curve {
    let mut curve = curve;
    change(&mut curve);
    curve
}

#[test]
fn a_field_must_be_32_to_256_bits_and_3_mod_4() {
    // 2³¹ - 1 is prime, and 3 mod 4, but only 31 bits.
    let short = with(ladder_32(), |c| c.p = u("7fffffff"));
    assert_eq!(check(short), Err(Weakness::FieldShape));
    // 1 mod 4.
    let one_mod_four = with(ladder_32(), |c| c.p -= U256::from_u32(2));
    assert_eq!(check(one_mod_four), Err(Weakness::FieldShape));
}

#[test]
fn coefficients_and_coordinates_must_be_reduced() {
    for change in [
        |c: &mut Curve| c.a = c.p,
        |c: &mut Curve| c.b = c.p + c.b,
        |c: &mut Curve| c.g.x = c.p + c.g.x,
        |c: &mut Curve| c.g.y = c.p + c.g.y,
    ] {
        assert_eq!(check(with(ladder_64(), change)), Err(Weakness::NotReduced));
    }
}

#[test]
fn a_singular_curve_is_refused() {
    // y² = x³ has a cusp at the origin. Its other points are as easy as addition modulo p.
    let cusp = with(ladder_64(), |c| {
        c.b = U256::ZERO;
        c.g = Point {
            x: U256::ONE,
            y: U256::ONE,
        };
    });
    assert_eq!(check(cusp), Err(Weakness::Singular));
}

#[test]
fn the_generator_must_be_on_the_curve() {
    let off = with(ladder_64(), |c| c.g.y += U256::ONE);
    assert_eq!(check(off), Err(Weakness::NotOnCurve));
}

#[test]
fn the_order_must_be_the_whole_groups() {
    // Half the order: if it were an order at all, the group would have twice as many points as
    // Hasse allows.
    let half = with(ladder_64(), |c| c.n >>= 1u32);
    assert_eq!(check(half), Err(Weakness::NotTheOrder));
}

#[test]
fn an_anomalous_curve_is_refused() {
    assert_eq!(check(anomalous_40()), Err(Weakness::Anomalous));
}

#[test]
fn a_small_embedding_degree_is_refused() {
    // An order dividing p - 1 has embedding degree 1, and one dividing p + 1, as a supersingular
    // curve's does, degree 2. Either moves the logarithm into a field of about p², and the
    // check comes before the orders are checked for primality.
    let degree_one = with(ladder_64(), |c| c.n = c.p - U256::ONE);
    assert_eq!(check(degree_one), Err(Weakness::SmallEmbeddingDegree));
    let degree_two = with(ladder_64(), |c| c.n = c.p + U256::ONE);
    assert_eq!(check(degree_two), Err(Weakness::SmallEmbeddingDegree));

    let (p, n) = (U256::from_u32(2), U256::from_u32(7));
    assert!(
        within(move || small_embedding_degree(p, n)),
        "2³ = 8 = 1 mod 7"
    );
    for curve in [ladder_64(), secp256k1(), p256()] {
        assert!(!within(move || small_embedding_degree(curve.p, curve.n)));
    }
}

#[test]
fn the_field_must_be_prime() {
    // 3215031751 = 151 · 751 · 28351 fools Miller–Rabin with each of the bases 2, 3, 5 and 7.
    // Here the bases come from the curve's hash, and it fools none of them for long.
    let p = u("bfa17dc7");
    assert_eq!(p, U256::from(3_215_031_751));
    // A curve through (1, 1) with a = 1, so b = -1, and a prime order near p.
    let curve = Curve {
        p,
        a: U256::ONE,
        b: p - U256::ONE,
        g: Point {
            x: U256::ONE,
            y: U256::ONE,
        },
        n: u("bfa17dd7"),
    };
    assert_eq!(check(curve), Err(Weakness::FieldNotPrime));
}

#[test]
fn the_order_must_be_prime() {
    let composite = with(ladder_64(), |c| c.n += U256::from_u32(2));
    assert_eq!(check(composite), Err(Weakness::OrderNotPrime));
}

#[test]
fn the_order_must_be_the_generators() {
    // The next prime after n, also within Hasse's bound of p + 1.
    let next = with(ladder_64(), |c| c.n = u("fffffffe47b840a9"));
    assert_eq!(check(next), Err(Weakness::WrongOrder));
}

#[test]
fn miller_rabin_with_hashed_bases_tells_primes_from_composites() {
    let primes = [
        u("7fffffff"),
        u("1fffffffffffffff"),
        u("7fffffffffffffffffffffffffffffff"),
        ladder_256().p,
        ladder_256().n,
        secp256k1().n,
        p256().p,
    ];
    let composites = [
        // Carmichael numbers, which fool Fermat's test with every base prime to them.
        U256::from(561),
        U256::from(1105),
        U256::from(1729),
        // Strong pseudoprimes to the bases 2, 3, 5 and 7, and to every prime base up to 37.
        U256::from(3_215_031_751),
        U256::from(3_825_123_056_546_413_051),
        U256::from(318_665_857_834_031_151_167_461),
        // A product of two 128-bit primes.
        ladder_128().p * ladder_128().n,
    ];
    let seed = seed("primality");
    for prime in primes {
        assert!(within(move || probably_prime(prime, &seed, 0)), "{prime:?}");
    }
    for composite in composites {
        assert!(
            !within(move || probably_prime(composite, &seed, 0)),
            "{composite:?}"
        );
    }
}

/////////////////////// Ristretto255 ///////////////////////////////////////////////////////////

#[test]
fn a_ristretto_logarithm_is_checked_by_the_host() {
    let seven = U256::from_u32(7);
    let point = within(move || ristretto::multiply(seven, &ristretto::BASEPOINT).unwrap());
    assert!(within(move || ristretto::is_log(seven, &point)));
    assert!(!within(move || ristretto::is_log(
        U256::from_u32(8),
        &point
    )));
    // Only a logarithm below the group's order counts, though ℓ + 7 multiplies to the same point.
    assert!(!within(move || ristretto::is_log(
        ristretto::ORDER + seven,
        &point
    )));
}

#[test]
fn a_hashed_ristretto_point_is_a_point_and_depends_on_the_seed() {
    let (one, two) = (seed("one"), seed("two"));
    let (a, b) = within(move || {
        (
            ristretto::hash_to_point(&one).unwrap(),
            ristretto::hash_to_point(&two).unwrap(),
        )
    });
    assert_ne!(a, b);
    assert!(within(move || ristretto::multiply(U256::ONE, &a) == Some(a)));
}
