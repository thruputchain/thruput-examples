//! The conviction a proposal needs, `m · S · (β / (β − r/R))²`: more the more of the treasury it
//! asks for. The README's "How it works" says where it comes from.

use thruput_sdk::*;

/// Basis points in one.
pub const BPS: u32 = 10_000;

/// The conviction a proposal asking for `amount` needs, with `funds` in the treasury and `supply`
/// the effective supply, rounded up. `max_share_bps` is `β` and `min_support_bps` is `m`, both in
/// basis points. `None` if the proposal asks for `β · funds` or more, or the threshold does not
/// fit an `i128`: then no stake can pass it.
pub fn threshold(
    amount: i128,
    funds: i128,
    supply: i128,
    max_share_bps: u32,
    min_support_bps: u32,
) -> Option<i128> {
    let unsigned = |value: i128| U256::from(u128::try_from(value).expect("amounts are positive"));

    // `β · R` and `r`, both in basis points of the funds token. Each is below 2^160.
    let reach = unsigned(funds) * max_share_bps;
    let ask = unsigned(amount) * BPS;
    if ask >= reach {
        return None;
    }
    let gap = reach - ask;
    let base = unsigned(supply) * min_support_bps;

    // The threshold in basis points, `base · reach² / gap²`, kept exact so that it rounds once.
    // With `base · reach = quotient · gap + remainder`, it is the main term
    // `quotient · reach / gap` plus the carry term `remainder · reach / gap²`.
    let (quotient, remainder) = mul_div_rem(base, reach, gap)?;
    let (main_term, main_leftover) = mul_div_rem(quotient, reach, gap)?;
    let (carry_term, carry_leftover) = mul_div_rem(remainder, reach, gap)?;
    let (carried, leftover) = (main_leftover + carry_term).div_rem(gap);
    let in_bps = main_term.checked_add(carried)?;
    let (needed, bps_leftover) = in_bps.div_rem_small(BPS);
    let needed = if bps_leftover == 0 && leftover.is_zero() && carry_leftover.is_zero() {
        needed
    } else {
        needed.checked_add(U256::ONE)?
    };
    i128::try_from(u128::try_from(needed).ok()?).ok()
}

// `x · y / d` and `x · y % d`, on the exact 512-bit product. `None` if the quotient overflows.
fn mul_div_rem(x: U256, y: U256, d: U256) -> Option<(U256, U256)> {
    Some((U256::checked_mul_div(x, y, d)?, U256::mul_mod(x, y, d)))
}
