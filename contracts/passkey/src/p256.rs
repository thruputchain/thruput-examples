//! P-256 ECDSA verification, in contract code.
//!
//! A passkey signs with ECDSA on NIST P-256 (secp256r1) and SHA-256: COSE algorithm -7, "ES256".
//! The chain has no host call for that curve, so the account checks the signature itself, in
//! ordinary RV32 code: some 9 million gas, which the account's tests measure.
//!
//! Numbers are 256 bits, kept as eight 32-bit limbs, least significant first. Arithmetic modulo the
//! field prime `p` and the group order `n` is Montgomery multiplication ([`Modulus`]), which needs
//! no division, only the 32-by-32-bit multiplies RV32 has. Points are in Jacobian coordinates, so
//! adding and doubling need no inversion either; the one inversion is at the end, to read off `x`.
//!
//! [`verify`] is the textbook check (SEC 1, section 4.1.4): with `w = s⁻¹ mod n`, compute
//! `u₁·G + u₂·Q`, where `u₁ = e·w` and `u₂ = r·w`, and accept if its `x` is `r` modulo `n`. The two
//! multiplications share one pass of doublings (Shamir's trick): 256 doublings and, on average, 192
//! additions.
//!
//! Every operation's cost depends on its inputs, so this code does not hide what it computes on.
//! That is fine for verifying, where everything is public, and is why there is no signing here.

use hex_literal::hex;

/// A 256-bit number: eight 32-bit limbs, least significant first.
pub type Limbs = [u32; 8];

const ZERO: Limbs = [0; 8];
const ONE: Limbs = [1, 0, 0, 0, 0, 0, 0, 0];

/// The field prime: `2²⁵⁶ - 2²²⁴ + 2¹⁹² + 2⁹⁶ - 1`.
pub const P: Modulus = Modulus::new(limbs(&hex!(
    "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"
)));

/// The order of the group `G` generates.
pub const N: Modulus = Modulus::new(limbs(&hex!(
    "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551"
)));

/// The curve is `y² = x³ - 3x + b` modulo `p`.
const B: Limbs = limbs(&hex!(
    "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"
));

/// The generator's `x`.
pub const GX: Limbs = limbs(&hex!(
    "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"
));

/// The generator's `y`.
pub const GY: Limbs = limbs(&hex!(
    "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"
));

/// A 32-byte big-endian number, as limbs.
pub const fn limbs(bytes: &[u8; 32]) -> Limbs {
    let mut out = ZERO;
    let mut i = 0;
    while i < 8 {
        let at = 28 - 4 * i;
        out[i] = u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        i += 1;
    }
    out
}

/// Limbs, as a 32-byte big-endian number.
pub fn bytes(value: &Limbs) -> [u8; 32] {
    let mut out = [0; 32];
    for (i, limb) in value.iter().enumerate() {
        let at = 28 - 4 * i;
        out[at..at + 4].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

/// Bit `i` of `n`.
fn bit(n: &Limbs, i: usize) -> bool {
    (n[i / 32] >> (i % 32)) & 1 == 1
}

/// `a < b`.
pub const fn less(a: &Limbs, b: &Limbs) -> bool {
    let mut i = 8;
    while i > 0 {
        i -= 1;
        if a[i] != b[i] {
            return a[i] < b[i];
        }
    }
    false
}

/// `a + b`, and the carry out.
const fn add(a: &Limbs, b: &Limbs) -> (Limbs, bool) {
    let mut out = ZERO;
    let mut carry = 0u64;
    let mut i = 0;
    while i < 8 {
        let sum = a[i] as u64 + b[i] as u64 + carry;
        out[i] = sum as u32;
        carry = sum >> 32;
        i += 1;
    }
    (out, carry != 0)
}

/// `a - b`, and the borrow out.
const fn sub(a: &Limbs, b: &Limbs) -> (Limbs, bool) {
    let mut out = ZERO;
    let mut borrow = 0u64;
    let mut i = 0;
    while i < 8 {
        let difference = (a[i] as u64).wrapping_sub(b[i] as u64 + borrow);
        out[i] = difference as u32;
        borrow = difference >> 63;
        i += 1;
    }
    (out, borrow != 0)
}

/// Arithmetic modulo an odd `modulus` above `2²⁵⁵`, in Montgomery form.
///
/// A number `a` is kept as `a·R mod m`, with `R = 2²⁵⁶`. Then the Montgomery product of two kept
/// numbers, `a·R · b·R · R⁻¹`, is `a·b` kept, and computing it needs only multiplies and shifts:
/// each step adds the multiple of `m` that clears the lowest limb, and drops that limb.
/// [`to_montgomery`](Self::to_montgomery) and [`from_montgomery`](Self::from_montgomery) convert.
/// Sums and differences are the same in either form.
pub struct Modulus {
    /// `m`.
    pub modulus: Limbs,
    /// `-m⁻¹ mod 2³²`: what clears the lowest limb.
    neg_inverse: u32,
    /// `R mod m`: one, kept.
    one: Limbs,
    /// `R² mod m`: multiplying by it keeps a number.
    r_squared: Limbs,
}

impl Modulus {
    /// The constants for `modulus`, computed when the program is compiled.
    pub const fn new(modulus: Limbs) -> Self {
        // m⁻¹ mod 2³² by Newton's iteration: each step doubles the bits that are right, and an
        // odd m's inverse starts right in its lowest bit.
        let mut inverse: u32 = 1;
        let mut i = 0;
        while i < 5 {
            inverse = inverse.wrapping_mul(2u32.wrapping_sub(modulus[0].wrapping_mul(inverse)));
            i += 1;
        }

        // R mod m is 2²⁵⁶ - m, since m is above 2²⁵⁵; doubling it 256 more times gives R² mod m.
        let one = sub(&ZERO, &modulus).0;
        let mut r_squared = one;
        let mut i = 0;
        while i < 256 {
            let (doubled, carry) = add(&r_squared, &r_squared);
            r_squared = if carry || !less(&doubled, &modulus) {
                sub(&doubled, &modulus).0
            } else {
                doubled
            };
            i += 1;
        }

        Self {
            modulus,
            neg_inverse: inverse.wrapping_neg(),
            one,
            r_squared,
        }
    }

    /// One, kept.
    pub fn one(&self) -> Limbs {
        self.one
    }

    /// The Montgomery product `a·b·R⁻¹ mod m`, for `a` and `b` below `m`: the product of two kept
    /// numbers, kept.
    pub fn mul(&self, a: &Limbs, b: &Limbs) -> Limbs {
        let m = &self.modulus;
        // The running total, one limb wider than a number, and its carry bit.
        let mut total = [0u32; 10];
        for &b_i in b {
            // total += a·bᵢ
            let mut carry = 0u64;
            for j in 0..8 {
                let sum = total[j] as u64 + a[j] as u64 * b_i as u64 + carry;
                total[j] = sum as u32;
                carry = sum >> 32;
            }
            let sum = total[8] as u64 + carry;
            total[8] = sum as u32;
            total[9] = (sum >> 32) as u32;

            // total = (total + q·m) / 2³², with q chosen to make the lowest limb zero.
            let q = total[0].wrapping_mul(self.neg_inverse) as u64;
            let mut carry = (total[0] as u64 + q * m[0] as u64) >> 32;
            for j in 1..8 {
                let sum = total[j] as u64 + q * m[j] as u64 + carry;
                total[j - 1] = sum as u32;
                carry = sum >> 32;
            }
            let sum = total[8] as u64 + carry;
            total[7] = sum as u32;
            total[8] = total[9] + (sum >> 32) as u32;
        }

        // The total is below 2m: one subtraction at most brings it below m.
        let mut out = ZERO;
        out.copy_from_slice(&total[..8]);
        if total[8] != 0 || !less(&out, m) {
            out = sub(&out, m).0;
        }
        out
    }

    /// `a²`, kept, for a kept `a`.
    pub fn square(&self, a: &Limbs) -> Limbs {
        self.mul(a, a)
    }

    /// `a + b mod m`, for `a` and `b` below `m`.
    pub fn add(&self, a: &Limbs, b: &Limbs) -> Limbs {
        let (sum, carry) = add(a, b);
        if carry || !less(&sum, &self.modulus) {
            sub(&sum, &self.modulus).0
        } else {
            sum
        }
    }

    /// `a - b mod m`, for `a` and `b` below `m`.
    pub fn sub(&self, a: &Limbs, b: &Limbs) -> Limbs {
        let (difference, borrow) = sub(a, b);
        if borrow {
            add(&difference, &self.modulus).0
        } else {
            difference
        }
    }

    /// `a`, kept: `a·R mod m`, for `a` below `m`.
    pub fn to_montgomery(&self, a: &Limbs) -> Limbs {
        self.mul(a, &self.r_squared)
    }

    /// A kept number, as itself.
    pub fn from_montgomery(&self, a: &Limbs) -> Limbs {
        self.mul(a, &ONE)
    }

    /// `a⁻¹`, kept, for a kept `a` that is not zero: `a^(m-2)`, by Fermat's little theorem, since
    /// `m` is prime. 256 squarings and a multiplication for each set bit of `m - 2`.
    pub fn invert(&self, a: &Limbs) -> Limbs {
        let exponent = sub(&self.modulus, &[2, 0, 0, 0, 0, 0, 0, 0]).0;
        let mut out = self.one;
        for i in (0..256).rev() {
            out = self.square(&out);
            if bit(&exponent, i) {
                out = self.mul(&out, a);
            }
        }
        out
    }
}

/// A point other than infinity, its coordinates kept modulo `p`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Affine {
    pub x: Limbs,
    pub y: Limbs,
}

/// A point in Jacobian coordinates, kept modulo `p`: `(X, Y, Z)` is the affine point
/// `(X/Z², Y/Z³)`, and `Z = 0` is the point at infinity.
#[derive(Clone, Copy, Debug)]
pub struct Jacobian {
    pub x: Limbs,
    pub y: Limbs,
    pub z: Limbs,
}

impl Jacobian {
    /// The point at infinity: the group's identity.
    pub const INFINITY: Self = Self {
        x: ZERO,
        y: ZERO,
        z: ZERO,
    };

    /// Whether this is the point at infinity.
    pub fn is_infinity(&self) -> bool {
        self.z == ZERO
    }

    /// `point`, with `Z = 1`.
    pub fn from_affine(point: &Affine) -> Self {
        Self {
            x: point.x,
            y: point.y,
            z: P.one(),
        }
    }

    /// The affine point, or `None` at infinity. Costs an inversion.
    pub fn to_affine(&self) -> Option<Affine> {
        if self.is_infinity() {
            return None;
        }
        let z_inverse = P.invert(&self.z);
        let z_inverse_squared = P.square(&z_inverse);
        Some(Affine {
            x: P.mul(&self.x, &z_inverse_squared),
            y: P.mul(&self.y, &P.mul(&z_inverse_squared, &z_inverse)),
        })
    }

    /// `2·self`: "dbl-2001-b" from the Explicit-Formulas Database, for curves with `a = -3`. Eight
    /// multiplications. Infinity doubles to infinity, since its `Z` stays zero.
    pub fn double(&self) -> Self {
        let delta = P.square(&self.z);
        let gamma = P.square(&self.y);
        let beta = P.mul(&self.x, &gamma);
        let product = P.mul(&P.sub(&self.x, &delta), &P.add(&self.x, &delta));
        let alpha = P.add(&product, &P.add(&product, &product));

        let beta_2 = P.add(&beta, &beta);
        let beta_4 = P.add(&beta_2, &beta_2);
        let x = P.sub(&P.square(&alpha), &P.add(&beta_4, &beta_4));

        let sum_squared = P.square(&P.add(&self.y, &self.z));
        let z = P.sub(&P.sub(&sum_squared, &gamma), &delta);

        let gamma_squared = P.square(&gamma);
        let gamma_squared_2 = P.add(&gamma_squared, &gamma_squared);
        let gamma_squared_4 = P.add(&gamma_squared_2, &gamma_squared_2);
        let gamma_squared_8 = P.add(&gamma_squared_4, &gamma_squared_4);
        let y = P.sub(&P.mul(&alpha, &P.sub(&beta_4, &x)), &gamma_squared_8);

        Self { x, y, z }
    }

    /// `self + other`: "madd-2007-bl" from the Explicit-Formulas Database, for an affine `other`.
    /// Eleven multiplications. The formula fails when the two points share an `x`, so that case
    /// is a doubling, or infinity.
    pub fn add_affine(&self, other: &Affine) -> Self {
        if self.is_infinity() {
            return Self::from_affine(other);
        }

        let z1z1 = P.square(&self.z);
        let u2 = P.mul(&other.x, &z1z1);
        let s2 = P.mul(&other.y, &P.mul(&self.z, &z1z1));
        let h = P.sub(&u2, &self.x);
        let s2_minus_y1 = P.sub(&s2, &self.y);
        if h == ZERO {
            // The same x: the same point, or its negation.
            return if s2_minus_y1 == ZERO {
                self.double()
            } else {
                Self::INFINITY
            };
        }
        let r = P.add(&s2_minus_y1, &s2_minus_y1);

        let hh = P.square(&h);
        let hh_2 = P.add(&hh, &hh);
        let i = P.add(&hh_2, &hh_2);
        let j = P.mul(&h, &i);
        let v = P.mul(&self.x, &i);

        let x = P.sub(&P.sub(&P.square(&r), &j), &P.add(&v, &v));
        let y1_j = P.mul(&self.y, &j);
        let y = P.sub(&P.mul(&r, &P.sub(&v, &x)), &P.add(&y1_j, &y1_j));
        let sum_squared = P.square(&P.add(&self.z, &h));
        let z = P.sub(&P.sub(&sum_squared, &z1z1), &hh);

        Self { x, y, z }
    }
}

/// The generator, kept.
pub fn generator() -> Affine {
    Affine {
        x: P.to_montgomery(&GX),
        y: P.to_montgomery(&GY),
    }
}

/// The point with big-endian coordinates `x` and `y`, if they are below `p` and on the curve.
///
/// Every point on P-256 but infinity generates the whole group, whose order is prime, so being on
/// the curve is all a public key needs.
pub fn decode_point(x: &[u8; 32], y: &[u8; 32]) -> Option<Affine> {
    let (x, y) = (limbs(x), limbs(y));
    if !less(&x, &P.modulus) || !less(&y, &P.modulus) {
        return None;
    }
    let point = Affine {
        x: P.to_montgomery(&x),
        y: P.to_montgomery(&y),
    };

    // y² = x³ - 3x + b
    let x_cubed = P.mul(&P.square(&point.x), &point.x);
    let three_x = P.add(&point.x, &P.add(&point.x, &point.x));
    let right = P.add(&P.sub(&x_cubed, &three_x), &P.to_montgomery(&B));
    (P.square(&point.y) == right).then_some(point)
}

/// `u₁·G + u₂·Q`, for `u₁` and `u₂` as plain numbers.
///
/// Shamir's trick: one pass over the bits from the top, doubling once per bit and adding `G`, `Q`
/// or `G + Q` as the two numbers' bits say. `G + Q` is made affine once, up front, so that every
/// addition is the cheaper mixed one.
pub fn double_mul(u1: &Limbs, u2: &Limbs, q: &Affine) -> Jacobian {
    let g = generator();
    let table = [
        None,
        Some(g),
        Some(*q),
        Jacobian::from_affine(&g).add_affine(q).to_affine(),
    ];

    let mut sum = Jacobian::INFINITY;
    for i in (0..256).rev() {
        sum = sum.double();
        let index = bit(u1, i) as usize | (bit(u2, i) as usize) << 1;
        if let Some(point) = &table[index] {
            sum = sum.add_affine(point);
        }
    }
    sum
}

/// Whether `(r, s)`, big-endian, is a signature by `key` on the 32-byte message digest `digest`.
pub fn verify(key: &Affine, digest: &[u8; 32], r: &[u8; 32], s: &[u8; 32]) -> bool {
    let (r, s) = (limbs(r), limbs(s));
    let in_range = |v: &Limbs| *v != ZERO && less(v, &N.modulus);
    if !in_range(&r) || !in_range(&s) {
        return false;
    }

    // The digest, as a number modulo n. It is below 2²⁵⁶, which is below 2n.
    let mut e = limbs(digest);
    if !less(&e, &N.modulus) {
        e = sub(&e, &N.modulus).0;
    }

    let w = N.invert(&N.to_montgomery(&s));
    let u1 = N.from_montgomery(&N.mul(&N.to_montgomery(&e), &w));
    let u2 = N.from_montgomery(&N.mul(&N.to_montgomery(&r), &w));

    let Some(point) = double_mul(&u1, &u2, key).to_affine() else {
        return false;
    };

    // x is below p, which is below 2n: one subtraction at most reduces it modulo n.
    let mut x = P.from_montgomery(&point.x);
    if !less(&x, &N.modulus) {
        x = sub(&x, &N.modulus).0;
    }
    x == r
}
