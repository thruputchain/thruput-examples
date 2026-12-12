//! Montgomery arithmetic modulo an odd number of `L` 32-bit limbs, little-endian, whose top bit is
//! set.
//!
//! Montgomery form keeps `a` as `a·R mod n`, with `R = 2^(32·L)`. Then the product of two numbers
//! in that form, divided by `R`, is their product in that form, and dividing by `R` needs no
//! division: [`Modulus::mul`] adds a multiple of `n` that clears the low limb, then drops it, once
//! a limb. The contract uses this at two sizes: 64 limbs for RSA-2048, and 4 for the 128-bit
//! primes of Wesolowski's proofs.
//!
//! Everything here is plain `u32` and `u64` arithmetic on fixed arrays. It allocates nothing,
//! calls nothing on the host, and runs the same in a native test as in the RV32 guest. The
//! functions are `const`, so the RSA-2048 constants are worked out by the compiler. None of it is
//! constant-time: every number it handles is public.

/// An odd modulus with its top bit set, and the constants its Montgomery arithmetic needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modulus<const L: usize> {
    n: [u32; L],
    // `-n^-1 mod 2^32`: the multiple of `n` that clears a limb, per unit of that limb.
    n_prime: u32,
    // 1 in Montgomery form: `R mod n`.
    one: [u32; L],
    // `R^2 mod n`. Multiplying by it puts a number into Montgomery form.
    r2: [u32; L],
}

impl<const L: usize> Modulus<L> {
    /// The constants for `n`, if it is odd and its top bit is set, and `L` is a power of two.
    pub const fn new(n: [u32; L]) -> Option<Self> {
        if !L.is_power_of_two() || n[0] & 1 == 0 || n[L - 1] >> 31 == 0 {
            return None;
        }
        // Newton's iteration doubles the low bits of `n^-1` that are right; an odd `n` is its own
        // inverse modulo 8, so four steps reach 32.
        let mut inverse = n[0];
        let mut step = 0;
        while step < 4 {
            inverse = inverse.wrapping_mul(2u32.wrapping_sub(n[0].wrapping_mul(inverse)));
            step += 1;
        }
        // `n > R/2`, so `R mod n` is `R - n`.
        let one = sub(&[0; L], &n).0;
        let mut modulus = Self {
            n,
            n_prime: inverse.wrapping_neg(),
            one,
            r2: one,
        };
        // 2 in Montgomery form, squared `log2(32·L)` times, is 2^(32·L) = R in Montgomery form:
        // `R·R mod n`.
        let mut power = modulus.add(&one, &one);
        let mut exponent = 32 * L;
        while exponent > 1 {
            power = modulus.mul(&power, &power);
            exponent /= 2;
        }
        modulus.r2 = power;
        Some(modulus)
    }

    pub const fn n(&self) -> &[u32; L] {
        &self.n
    }

    /// 1, in Montgomery form.
    pub const fn one(&self) -> [u32; L] {
        self.one
    }

    /// `a + b mod n`, for `a` and `b` below `n`, in either form.
    pub const fn add(&self, a: &[u32; L], b: &[u32; L]) -> [u32; L] {
        let (sum, carry) = add(a, b);
        if carry || !less(&sum, &self.n) {
            sub(&sum, &self.n).0
        } else {
            sum
        }
    }

    /// `a·b/R mod n`: the product, in Montgomery form, of two numbers in Montgomery form. The
    /// result is below `n` if `a·b < n·R`, which holds when either is below `n`.
    ///
    /// This is the coarsely integrated operand scanning (CIOS) method: each pass adds `a[i]·b`,
    /// then the multiple of `n` that clears the low limb, and shifts that limb out.
    pub const fn mul(&self, a: &[u32; L], b: &[u32; L]) -> [u32; L] {
        let mut t = [0u32; L];
        // The two limbs above `t`'s `L`.
        let mut high: u32 = 0;
        let mut i = 0;
        while i < L {
            let ai = a[i] as u64;
            let mut carry: u64 = 0;
            let mut j = 0;
            while j < L {
                // At most (2^32 - 1)^2 + 2·(2^32 - 1) = 2^64 - 1: no overflow.
                let s = t[j] as u64 + ai * b[j] as u64 + carry;
                t[j] = s as u32;
                carry = s >> 32;
                j += 1;
            }
            let s = high as u64 + carry;
            high = s as u32;
            let top = (s >> 32) as u32;

            let m = t[0].wrapping_mul(self.n_prime) as u64;
            // `t[0] + m·n[0]` is a multiple of 2^32: only its carry is kept.
            let mut carry = (t[0] as u64 + m * self.n[0] as u64) >> 32;
            let mut j = 1;
            while j < L {
                let s = t[j] as u64 + m * self.n[j] as u64 + carry;
                t[j - 1] = s as u32;
                carry = s >> 32;
                j += 1;
            }
            let s = high as u64 + carry;
            t[L - 1] = s as u32;
            high = top + (s >> 32) as u32;
            i += 1;
        }
        // Below 2n: one subtraction at most.
        if high != 0 || !less(&t, &self.n) {
            sub(&t, &self.n).0
        } else {
            t
        }
    }

    /// `a` in Montgomery form, for `a` below `n`.
    pub const fn to_montgomery(&self, a: &[u32; L]) -> [u32; L] {
        self.mul(a, &self.r2)
    }

    /// `a` out of Montgomery form.
    pub const fn from_montgomery(&self, a: &[u32; L]) -> [u32; L] {
        let mut unit = [0u32; L];
        unit[0] = 1;
        self.mul(a, &unit)
    }

    /// `a^e`, for `a` in Montgomery form: square and multiply, from the top bit of `e` down.
    pub fn pow(&self, a: &[u32; L], e: u128) -> [u32; L] {
        let mut acc = self.one;
        for bit in (0..128 - e.leading_zeros()).rev() {
            acc = self.mul(&acc, &acc);
            if (e >> bit) & 1 == 1 {
                acc = self.mul(&acc, a);
            }
        }
        acc
    }

    /// `a^e·b^f`, for `a` and `b` in Montgomery form, in one pass over the bits of both exponents
    /// (Shamir's trick): a squaring a bit, and a multiplication by `a`, `b` or `a·b`.
    pub fn pow_product(&self, a: &[u32; L], e: u128, b: &[u32; L], f: u128) -> [u32; L] {
        let ab = self.mul(a, b);
        let mut acc = self.one;
        for bit in (0..128 - (e | f).leading_zeros()).rev() {
            acc = self.mul(&acc, &acc);
            match ((e >> bit) & 1, (f >> bit) & 1) {
                (1, 1) => acc = self.mul(&acc, &ab),
                (1, 0) => acc = self.mul(&acc, a),
                (0, 1) => acc = self.mul(&acc, b),
                _ => {}
            }
        }
        acc
    }
}

/// `a + b`, and whether it carried out of the top limb.
pub const fn add<const L: usize>(a: &[u32; L], b: &[u32; L]) -> ([u32; L], bool) {
    let mut out = [0u32; L];
    let mut carry = 0u64;
    let mut i = 0;
    while i < L {
        let s = a[i] as u64 + b[i] as u64 + carry;
        out[i] = s as u32;
        carry = s >> 32;
        i += 1;
    }
    (out, carry != 0)
}

/// `a - b`, and whether it borrowed: modulo 2^(32·L).
pub const fn sub<const L: usize>(a: &[u32; L], b: &[u32; L]) -> ([u32; L], bool) {
    let mut out = [0u32; L];
    let mut borrow = 0u64;
    let mut i = 0;
    while i < L {
        let d = (a[i] as u64).wrapping_sub(b[i] as u64 + borrow);
        out[i] = d as u32;
        borrow = d >> 63;
        i += 1;
    }
    (out, borrow != 0)
}

/// Whether `a < b`.
pub const fn less<const L: usize>(a: &[u32; L], b: &[u32; L]) -> bool {
    let mut i = L;
    while i > 0 {
        i -= 1;
        if a[i] != b[i] {
            return a[i] < b[i];
        }
    }
    false
}

/// Whether `a` is zero.
pub const fn is_zero<const L: usize>(a: &[u32; L]) -> bool {
    let mut i = 0;
    while i < L {
        if a[i] != 0 {
            return false;
        }
        i += 1;
    }
    true
}

/// The number whose big-endian bytes are `bytes`, which must be `4·L` long.
pub const fn from_be_bytes<const L: usize>(bytes: &[u8]) -> [u32; L] {
    assert!(bytes.len() == 4 * L);
    let mut out = [0u32; L];
    let mut i = 0;
    while i < L {
        let at = bytes.len() - 4 * (i + 1);
        out[i] = u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        i += 1;
    }
    out
}

/// Write `a`'s big-endian bytes to `out`, which must be `4·L` long.
pub fn to_be_bytes<const L: usize>(a: &[u32; L], out: &mut [u8]) {
    assert_eq!(out.len(), 4 * L);
    for (i, limb) in a.iter().enumerate() {
        let at = out.len() - 4 * (i + 1);
        out[at..at + 4].copy_from_slice(&limb.to_be_bytes());
    }
}
