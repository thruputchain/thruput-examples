//! What the tests share: curves, and arithmetic on the small ones written apart from the
//! contract's, with a solver.
#![allow(dead_code)]

use canary::curve::{Curve, Point};
use std::collections::HashMap;
use thruput_sdk::U256;

/// A number from its hex digits.
pub fn u(hex: &str) -> U256 {
    let padded = format!("{hex:0>64}");
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&padded[2 * i..2 * i + 2], 16).unwrap();
    }
    U256::from_be_bytes(bytes)
}

/////////////////////// Curves ///////////////////////////////////////////////////////////////////

// The `ladder_` curves are `y² = x³ + b` modulo the largest prime p of their size with
// p ≡ 7 (mod 12) for which some b gives a group of prime order n, no longer than p; then the
// smallest such b, and the point with the smallest x as g. They are found by complex
// multiplication: for p ≡ 1 (mod 3), write p = A² + 3B², and the curves y² = x³ + b have one of six
// orders, p + 1 - t for t among ±2A and ±(A ± 3B).

/// The 32-bit curve.
pub fn ladder_32() -> Curve {
    Curve {
        p: u("fffff9af"),
        a: u("0"),
        b: u("7"),
        g: Point {
            x: u("1"),
            y: u("3cad5d2d"),
        },
        n: u("fffe390b"),
    }
}

/// The 36-bit curve.
pub fn ladder_36() -> Curve {
    Curve {
        p: u("ffffffe17"),
        a: u("0"),
        b: u("3"),
        g: Point {
            x: u("1"),
            y: u("2"),
        },
        n: u("ffffd5109"),
    }
}

/// The 40-bit curve.
pub fn ladder_40() -> Curve {
    Curve {
        p: u("fffffffceb"),
        a: u("0"),
        b: u("b"),
        g: Point {
            x: u("3"),
            y: u("3d6e3521f0"),
        },
        n: u("ffffe1babb"),
    }
}

/// The 64-bit curve.
pub fn ladder_64() -> Curve {
    Curve {
        p: u("fffffffffffffe3b"),
        a: u("0"),
        b: u("2"),
        g: Point {
            x: u("2"),
            y: u("eaf2eac73fa0334e"),
        },
        n: u("fffffffe47b84085"),
    }
}

/// The 128-bit curve.
pub fn ladder_128() -> Curve {
    Curve {
        p: u("ffffffffffffffffffffffffffff6f97"),
        a: u("0"),
        b: u("3"),
        g: Point {
            x: u("1"),
            y: u("2"),
        },
        n: u("fffffffffffffffe6f8f5c4939540a9b"),
    }
}

/// The 256-bit curve.
pub fn ladder_256() -> Curve {
    Curve {
        p: u("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffd22b"),
        a: u("0"),
        b: u("2"),
        g: Point {
            x: u("2"),
            y: u("7083cd49e74fd28f9cb88a4790b8e67025181522017c47b4e49bd7c3f9f06d55"),
        },
        n: u("fffffffffffffffffffffffffffffffee04b25967f84c306b1494ffd31a2f9c3"),
    }
}

/// A 40-bit curve with exactly `p` points: anomalous, so Smart's attack breaks it.
pub fn anomalous_40() -> Curve {
    Curve {
        p: u("8000f0a98b"),
        a: u("0"),
        b: u("c"),
        g: Point {
            x: u("1"),
            y: u("35030545f8"),
        },
        n: u("8000f0a98b"),
    }
}

/// A 64-bit curve with `a = -3`, as NIST's curves have, so that doubling takes its general path.
/// Its order, found by baby steps and giant steps within Hasse's bound, is 65 bits long.
pub fn minus_three_64() -> Curve {
    Curve {
        p: u("ffffffffffffff43"),
        a: u("ffffffffffffff40"),
        b: u("11"),
        g: Point {
            x: u("1"),
            y: u("c52cfe3fcd203fa4"),
        },
        n: u("1000000016ac6624d"),
    }
}

/// secp256k1: Bitcoin's and Ethereum's curve, from SEC 2.
pub fn secp256k1() -> Curve {
    Curve {
        p: u("fffffffffffffffffffffffffffffffffffffffffffffffffffffffefffffc2f"),
        a: u("0"),
        b: u("7"),
        g: Point {
            x: u("79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798"),
            y: u("483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8"),
        },
        n: u("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141"),
    }
}

/// NIST P-256: the curve under passkeys and most TLS, from FIPS 186.
pub fn p256() -> Curve {
    Curve {
        p: u("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"),
        a: u("ffffffff00000001000000000000000000000000fffffffffffffffffffffffc"),
        b: u("5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"),
        g: Point {
            x: u("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"),
            y: u("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"),
        },
        n: u("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551"),
    }
}

/////////////////////// Small curves, in u128 /////////////////////////////////////////////////

/// A point on a small curve, or `None` for the identity.
pub type Affine = Option<(u128, u128)>;

/// A curve whose `p` fits in 64 bits, so that a product fits in a `u128`.
pub struct Small {
    pub p: u128,
    pub a: u128,
    pub b: u128,
    pub g: (u128, u128),
    pub n: u128,
}

fn small(x: U256) -> u128 {
    x.try_into().unwrap()
}

impl Small {
    pub fn of(curve: &Curve) -> Self {
        assert!(curve.p.bit_len() <= 64, "too large for a small curve");
        Self {
            p: small(curve.p),
            a: small(curve.a),
            b: small(curve.b),
            g: (small(curve.g.x), small(curve.g.y)),
            n: small(curve.n),
        }
    }

    pub fn point(point: &Point) -> (u128, u128) {
        (small(point.x), small(point.y))
    }

    fn mul(&self, x: u128, y: u128) -> u128 {
        x * y % self.p
    }

    fn pow(&self, mut x: u128, mut e: u128) -> u128 {
        let mut result = 1;
        while e > 0 {
            if e & 1 == 1 {
                result = self.mul(result, x);
            }
            x = self.mul(x, x);
            e >>= 1;
        }
        result
    }

    fn inverse(&self, x: u128) -> u128 {
        self.pow(x, self.p - 2)
    }

    pub fn contains(&self, (x, y): (u128, u128)) -> bool {
        let rhs = (self.mul(self.mul(x, x), x) + self.mul(self.a, x) + self.b) % self.p;
        self.mul(y, y) == rhs
    }

    /// In affine coordinates, with an inversion each time: slow, and plainly right.
    pub fn add(&self, q: Affine, r: Affine) -> Affine {
        let ((x1, y1), (x2, y2)) = match (q, r) {
            (None, r) => return r,
            (q, None) => return q,
            (Some(q), Some(r)) => (q, r),
        };
        let slope = if x1 == x2 {
            if (y1 + y2) % self.p == 0 {
                return None;
            }
            let numerator = (3 * self.mul(x1, x1) + self.a) % self.p;
            self.mul(numerator, self.inverse(2 * y1 % self.p))
        } else {
            let rise = (y2 + self.p - y1) % self.p;
            self.mul(rise, self.inverse((x2 + self.p - x1) % self.p))
        };
        let x = (self.mul(slope, slope) + 2 * self.p - x1 - x2) % self.p;
        let y = (self.mul(slope, (x1 + self.p - x) % self.p) + self.p - y1) % self.p;
        Some((x, y))
    }

    pub fn times(&self, mut k: u128, q: Affine) -> Affine {
        let (mut sum, mut double) = (None, q);
        while k > 0 {
            if k & 1 == 1 {
                sum = self.add(sum, double);
            }
            double = self.add(double, double);
            k >>= 1;
        }
        sum
    }

    /// The logarithm of `target`, base `g`, by baby steps and giant steps: about `2·√n` additions.
    pub fn log(&self, target: (u128, u128)) -> u128 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a square root of a `u128` is non-negative and fits"
        )]
        let steps = (self.n as f64).sqrt() as u128 + 1;
        let mut baby = HashMap::new();
        let mut point = None;
        for j in 0..steps {
            if let Some(p) = point {
                baby.insert(p, j);
            }
            point = self.add(point, Some(self.g));
        }
        // point is steps·g; a giant step subtracts it.
        let (x, y) = point.unwrap();
        let giant = Some((x, (self.p - y) % self.p));
        let mut at = Some(target);
        for i in 0..steps {
            match at {
                None => return i * steps % self.n,
                Some(at) => {
                    if let Some(j) = baby.get(&at) {
                        return (i * steps + j) % self.n;
                    }
                }
            }
            at = self.add(at, giant);
        }
        panic!("no logarithm: is the target a multiple of g?");
    }
}
