//! RSA PKCS #1 v1.5 with SHA-256, DKIM's `rsa-sha256`, in Montgomery arithmetic on 32-bit limbs,
//! least significant first. Not constant time: nothing checked on chain is secret.

// The fewest bits a key may have, RFC 8301's floor, and the most, which bounds a check's gas.
const MIN_BITS: usize = 1024;
const MAX_BITS: usize = 2048;

/// The most bytes a modulus or a signature has.
pub const MAX_BYTES: usize = MAX_BITS / 8;

// The public exponent of every DKIM key.
const EXPONENT: [u8; 3] = [0x01, 0x00, 0x01];

const MAX_LIMBS: usize = MAX_BITS / 32;

type Limbs = [u32; MAX_LIMBS];

/// The DER encoding of a SHA-256 `DigestInfo`, which comes before the digest in a padded block:
/// RFC 8017, section 9.2, note 1.
const SHA256_INFO: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

/// An RSA public key: a modulus, with the exponent 65537.
pub struct PublicKey {
    n: Limbs,
    /// How many limbs `n` has.
    len: usize,
    /// `-n⁻¹ mod 2³²`, which a Montgomery product needs.
    n_inv: u32,
    /// `R² mod n`, where `R` is `2^(32 len)`: multiplying by it in Montgomery's form moves a number
    /// into that form.
    r2: Limbs,
}

impl PublicKey {
    /// The key with `modulus`, big-endian. `None` unless the modulus is odd, its top bit is set,
    /// and it has a whole number of 32-bit limbs, from 1024 to 2048 bits.
    pub fn new(modulus: &[u8]) -> Option<Self> {
        let mut key = Self::without_r2(modulus)?;
        // `R mod n` is `R - n`, since the top bit of `n` is set, and it is 1 in Montgomery's form.
        // Doubling it gives 2, and raising 2 to the power `32 len` gives `R`, whose form is `R²`.
        let two = key.double(&key.one());
        key.r2 = key.pow_mont(&two, &((32 * key.len) as u32).to_be_bytes());
        Some(key)
    }

    /// The key with `modulus` and the `R² mod n` that [`write_r2`](Self::write_r2) wrote for it,
    /// without the eleven squares `new` takes to find it.
    pub fn with_r2(modulus: &[u8], r2: &[u8]) -> Option<Self> {
        let mut key = Self::without_r2(modulus)?;
        if r2.len() != modulus.len() {
            return None;
        }
        key.r2 = from_be(r2, key.len);
        Some(key)
    }

    /// Write `R² mod n`, big-endian, into `out`, which is [`byte_len`](Self::byte_len) long.
    pub fn write_r2(&self, out: &mut [u8]) {
        to_be(&self.r2, self.len, out);
    }

    // The key with `modulus`, all but `R² mod n`.
    fn without_r2(modulus: &[u8]) -> Option<Self> {
        let bytes = modulus.len();
        let fits = bytes.is_multiple_of(4) && (MIN_BITS / 8..=MAX_BYTES).contains(&bytes);
        if !fits || modulus[0] & 0x80 == 0 || modulus[bytes - 1] & 1 == 0 {
            return None;
        }
        let len = bytes / 4;
        let n = from_be(modulus, len);

        // Newton's iteration doubles the bits of an inverse each step: an odd number is its own
        // inverse modulo 8, so four steps reach 48 bits, past the 32 needed.
        let mut inv = n[0];
        for _ in 0..4 {
            inv = inv.wrapping_mul(2u32.wrapping_sub(n[0].wrapping_mul(inv)));
        }
        Some(Self {
            n,
            len,
            n_inv: inv.wrapping_neg(),
            r2: [0; MAX_LIMBS],
        })
    }

    /// The bytes the modulus has, and every signature with this key.
    pub fn byte_len(&self) -> usize {
        4 * self.len
    }

    /// Whether `signature` is this key's PKCS #1 v1.5 signature on the SHA-256 digest `digest`.
    pub fn verify(&self, digest: &[u8; 32], signature: &[u8]) -> bool {
        let mut opened = [0u8; MAX_BYTES];
        let opened = &mut opened[..self.byte_len()];
        let mut padded = [0u8; MAX_BYTES];
        let padded = &mut padded[..self.byte_len()];
        self.pad(digest, padded);
        // A signature as long as the key and below its modulus: one number has one encoding, so
        // nobody makes a second signature from a first by adding the modulus.
        self.pow(signature, &EXPONENT, opened) && opened == padded
    }

    /// The block a signature on `digest` opens to: `00 01 FF … FF 00`, the `DigestInfo` and the
    /// digest, as long as the key. `out` must be [`byte_len`](Self::byte_len) long.
    pub fn pad(&self, digest: &[u8; 32], out: &mut [u8]) {
        let k = out.len();
        let info = k - 32 - SHA256_INFO.len();
        out.fill(0xff);
        out[0] = 0x00;
        out[1] = 0x01;
        out[info - 1] = 0x00;
        out[info..k - 32].copy_from_slice(&SHA256_INFO);
        out[k - 32..].copy_from_slice(digest);
    }

    /// Write `base^exponent mod n` into `out`, all big-endian, `base` and `out`
    /// [`byte_len`](Self::byte_len) long, or return false if `base` is not, or not below `n`.
    pub fn pow(&self, base: &[u8], exponent: &[u8], out: &mut [u8]) -> bool {
        if base.len() != self.byte_len() {
            return false;
        }
        let base = from_be(base, self.len);
        if !self.below_n(&base) {
            return false;
        }
        let power = self.pow_mont(&self.mul(&base, &self.r2), exponent);
        let mut unit = [0; MAX_LIMBS];
        unit[0] = 1;
        to_be(&self.mul(&power, &unit), self.len, out);
        true
    }

    // `R mod n`: 1 in Montgomery's form.
    fn one(&self) -> Limbs {
        let mut out = [0; MAX_LIMBS];
        let mut borrow = 0u64;
        for (o, &n) in out.iter_mut().zip(&self.n[..self.len]) {
            let d = 0u64.wrapping_sub(n as u64).wrapping_sub(borrow);
            *o = d as u32;
            borrow = (d >> 63) & 1;
        }
        out
    }

    // `2a mod n`, for `a` below `n`.
    fn double(&self, a: &Limbs) -> Limbs {
        let mut out = [0; MAX_LIMBS];
        let mut carry = 0;
        for (o, &x) in out.iter_mut().zip(&a[..self.len]) {
            *o = (x << 1) | carry;
            carry = x >> 31;
        }
        if carry != 0 || !self.below_n(&out) {
            self.sub_n(&mut out);
        }
        out
    }

    // `base^exponent`, all in Montgomery's form, with `exponent` big-endian. Left to right, from
    // the first set bit: 65537 takes sixteen squares and a product.
    fn pow_mont(&self, base: &Limbs, exponent: &[u8]) -> Limbs {
        let mut acc: Option<Limbs> = None;
        for byte in exponent {
            for bit in (0..8).rev() {
                let set = (byte >> bit) & 1 == 1;
                acc = match acc {
                    None if set => Some(*base),
                    None => None,
                    Some(a) => {
                        let square = self.mul(&a, &a);
                        Some(if set { self.mul(&square, base) } else { square })
                    }
                };
            }
        }
        acc.unwrap_or_else(|| self.one())
    }

    // The Montgomery product `a b R⁻¹ mod n`, for `a` and `b` below `n`. A limb of `a` at a time,
    // `t` takes `a_i b` and the multiple `m n` of the modulus that clears its low limb, and shifts
    // down a limb: one pass over both products.
    fn mul(&self, a: &Limbs, b: &Limbs) -> Limbs {
        let len = self.len;
        let (n, b) = (&self.n[..len], &b[..len]);
        let mut acc = [0u32; MAX_LIMBS + 1];
        let t = &mut acc[..=len];
        for &ai in &a[..len] {
            let ai = ai as u64;
            let s = t[0] as u64 + ai * b[0] as u64;
            let m = (s as u32).wrapping_mul(self.n_inv) as u64;
            // Two carries, one for each product. No step overflows: (2³² - 1)² + 2 (2³² - 1) is
            // 2⁶⁴ - 1.
            let mut carry_ab = s >> 32;
            let mut carry_mn = ((s as u32) as u64 + m * n[0] as u64) >> 32;
            for j in 1..len {
                let s = t[j] as u64 + ai * b[j] as u64 + carry_ab;
                carry_ab = s >> 32;
                let r = (s as u32) as u64 + m * n[j] as u64 + carry_mn;
                carry_mn = r >> 32;
                t[j - 1] = r as u32;
            }
            let s = t[len] as u64 + carry_ab + carry_mn;
            t[len - 1] = s as u32;
            t[len] = (s >> 32) as u32;
        }
        // Now t is below 2n.
        let mut out = [0; MAX_LIMBS];
        out[..len].copy_from_slice(&t[..len]);
        if t[len] != 0 || !self.below_n(&out) {
            self.sub_n(&mut out);
        }
        out
    }

    fn below_n(&self, a: &Limbs) -> bool {
        for i in (0..self.len).rev() {
            if a[i] != self.n[i] {
                return a[i] < self.n[i];
            }
        }
        false
    }

    // `a - n`, dropping the borrow out of the top limb.
    fn sub_n(&self, a: &mut Limbs) {
        let mut borrow = 0u64;
        for (x, &n) in a.iter_mut().zip(&self.n[..self.len]) {
            let d = (*x as u64).wrapping_sub(n as u64).wrapping_sub(borrow);
            *x = d as u32;
            borrow = (d >> 63) & 1;
        }
    }
}

// The `len`-limb number with big-endian bytes `bytes`, which are `4 len` long.
fn from_be(bytes: &[u8], len: usize) -> Limbs {
    let mut out = [0; MAX_LIMBS];
    for (i, chunk) in bytes.rchunks_exact(4).take(len).enumerate() {
        out[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    out
}

fn to_be(a: &Limbs, len: usize, out: &mut [u8]) {
    for (i, chunk) in out.rchunks_exact_mut(4).take(len).enumerate() {
        chunk.copy_from_slice(&a[i].to_be_bytes());
    }
}
