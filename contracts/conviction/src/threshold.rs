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
    let once = U256::checked_mul_div_rounding(base, reach, gap, Rounding::Ceil)?;
    let twice = U256::checked_mul_div_rounding(once, reach, gap, Rounding::Ceil)?;
    let needed = twice.ceil_div(U256::from_u32(BPS));
    i128::try_from(u128::try_from(needed).ok()?).ok()
}
