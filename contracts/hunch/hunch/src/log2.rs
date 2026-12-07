//! Base-2 logarithms of whole numbers, in fixed point.
//!
//! The truth serum scores answers in bits: how surprising an answer was, and how far a prediction
//! missed. A contract has no floating point it can rely on, so [`log2`] works in integers. Its
//! result is in units of 2^-32 bits: `log2(8)` is `3 << 32`.
//!
//! Two properties matter more than accuracy, and the tests check both over every input the
//! contract uses: `log2(1)` is exactly zero, and `log2` never decreases. The serum's bound on what
//! a respondent can lose rests on them, not on the last bit of precision.

/// The fractional bits in [`log2`]'s result.
pub const FRACTION_BITS: u32 = 32;

/// One bit, in the units [`log2`] returns.
pub const ONE: i128 = 1 << FRACTION_BITS;

/// `log2(x)` in units of 2^-32 bits, for `x ≥ 1`. Within two units of the true value.
///
/// The whole part is the position of `x`'s highest bit. For the fraction, scale `x` to a mantissa
/// `m` in `[1, 2)`, and square it: if `m²` reaches 2, the next bit of `log2(m)` is 1, and `m²/2`
/// carries on; otherwise it is 0, and `m²` does. Thirty-two squarings give thirty-two bits. Each
/// step rounds down, and rounding down keeps order, so a larger `x` never gets a smaller result.
pub fn log2(x: u32) -> i128 {
    assert!(x > 0, "log2 of zero");
    let whole = 31 - x.leading_zeros();
    // The mantissa, with 63 fractional bits: in [2^63, 2^64).
    let mut m = u128::from(x) << (63 - whole);
    let mut fraction = 0u64;
    for bit in (0..FRACTION_BITS).rev() {
        // Below 2^128, since m is below 2^64.
        m = (m * m) >> 63;
        if m >> 64 != 0 {
            m >>= 1;
            fraction |= 1 << bit;
        }
    }
    (i128::from(whole) << FRACTION_BITS) | i128::from(fraction)
}
