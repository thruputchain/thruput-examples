//! Conviction from two sums that merge: a proposal's stake, and what its stakes earn by the time
//! it closes, measured on a clock that doubles every half-life. The README's "How it works"
//! derives them.

use thruput_sdk::*;

// The clock's fixed-point bits: it reads `2^CLOCK_BITS` when a proposal is created.
const CLOCK_BITS: u32 = 16;

/// The clock when a proposal is created: `g(c)`, as an integer.
pub const CLOCK_AT_START: i128 = 1 << CLOCK_BITS;

/// The most half-lives a proposal stays open.
pub const MAX_HALF_LIVES: u32 = 32;

/// The clock after [`MAX_HALF_LIVES`] half-lives: `G`.
pub const CLOCK_AT_END: i128 = CLOCK_AT_START << MAX_HALF_LIVES;

/// The most a proposal may hold staked: times [`CLOCK_AT_END`], below `2^126`, so that a
/// proposal's earnings to the end fit an `i128`.
pub const MAX_STAKE: i128 = 1 << (126 - CLOCK_BITS - MAX_HALF_LIVES);

// The clock's fractional powers, `2^(2^−(k+1))` for each bit `k` of the fraction of a half-life,
// in 2.62 fixed point and rounded down, so that the clock never runs fast.
const ROOT_BITS: u32 = 62;
const FRACTION_BITS: u32 = 48;
const ROOTS: [u128; FRACTION_BITS as usize] = [
    0x5a827999fcef3242,
    0x4c1bf828c6dc54b7,
    0x45cae0f1f545eb73,
    0x42d561b3e6243d8a,
    0x4166c34c5615d0eb,
    0x40b268f9de0183b9,
    0x4058f6a7ecccd5b6,
    0x402c6be96af2fb58,
    0x4016321b687027a8,
    0x400b18178ba33b14,
    0x40058bce410147e8,
    0x4002c5d7bff71dae,
    0x400162e807ee7e5b,
    0x4000b1730df6a524,
    0x400058b9497b8151,
    0x40002c5c955dd701,
    0x4000162e46d6f26b,
    0x40000b1722757b1b,
    0x4000058b90fd3e0c,
    0x400002c5c86f3f26,
    0x40000162e433c79b,
    0x400000b17218edcf,
    0x40000058b90c3968,
    0x4000002c5c860d54,
    0x400000162e4302d2,
    0x4000000b17218073,
    0x400000058b90bffc,
    0x40000002c5c85fee,
    0x4000000162e42ff3,
    0x40000000b17217f8,
    0x4000000058b90bfc,
    0x400000002c5c85fe,
    0x40000000162e42fe,
    0x400000000b17217f,
    0x40000000058b90bf,
    0x4000000002c5c85f,
    0x400000000162e42f,
    0x4000000000b17217,
    0x400000000058b90b,
    0x40000000002c5c85,
    0x4000000000162e42,
    0x40000000000b1721,
    0x4000000000058b90,
    0x400000000002c5c8,
    0x40000000000162e4,
    0x400000000000b172,
    0x40000000000058b9,
    0x4000000000002c5c,
];

/// The clock `elapsed` after a proposal's creation, `CLOCK_AT_START · 2^(elapsed / half_life)`,
/// rounded down. It never runs backward: a later `elapsed` never reads less.
///
/// `elapsed` is at most [`MAX_HALF_LIVES`] half-lives, and `half_life` is not zero. Divides
/// through a runtime operation, so off the chain it runs only in a test frame.
pub fn clock(elapsed: TimeSpan, half_life: TimeSpan) -> i128 {
    let (whole, rest) = elapsed
        .checked_div_rem(half_life)
        .expect("a half-life is never zero");
    let whole = u32::try_from(whole)
        .ok()
        .filter(|&whole| whole <= MAX_HALF_LIVES)
        .expect("a proposal is open at most MAX_HALF_LIVES half-lives");

    // The fraction of a half-life past the whole ones, in `FRACTION_BITS`, and two to its power in
    // 2.62 fixed point: one root for each bit set. Each product is below 2^126.
    let fraction = (rest.as_nanos() << FRACTION_BITS) / half_life.as_nanos();
    let mut power: u128 = 1 << ROOT_BITS;
    for (bit, root) in (0..FRACTION_BITS).rev().zip(ROOTS) {
        if (fraction >> bit) & 1 == 1 {
            power = (power * root) >> ROOT_BITS;
        }
    }

    // `power` is below 2^63, so the shift leaves at most `CLOCK_AT_END`.
    let reading = power >> (ROOT_BITS - CLOCK_BITS - whole);
    i128::try_from(reading).expect("the clock is at most 2^48")
}

/// What `amount`, staked when the clock reads `reading`, earns by the time the proposal closes.
pub fn earnings_to_end(amount: i128, reading: i128) -> i128 {
    amount * (CLOCK_AT_END - reading)
}

/// A proposal's conviction when the clock reads `reading`, from its stake and its stakes'
/// earnings to the end, rounded down.
pub fn conviction(stake: i128, earnings: i128, reading: i128) -> i128 {
    (earnings - earnings_to_end(stake, reading)) / reading
}
