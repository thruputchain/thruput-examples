//! Top trading cycles: who gets whose lot.
//!
//! Every trader brings one lot and ranks the lots they would rather have, best first. Each trader
//! points at the owner of their favourite lot still on the table, or at themselves once nothing
//! they ranked is left. Following the pointers from anyone must come back round to someone already
//! passed, so there is always a cycle. Everyone on it takes the lot they point at, and leaves with
//! it. The rest point again, and so on, until the table is empty.
//!
//! The result (Shapley and Scarf's *core* of a housing market, found by Gale's algorithm) has
//! three properties that matter for a contract anyone can enter:
//!
//! - **Nobody leaves worse off.** A trader is only ever handed a lot they ranked, or their own.
//! - **No lie pays.** Ranking your true preferences is at least as good as any other ranking,
//!   whatever everyone else ranks. So rankings can be public: seeing everyone else's gives you
//!   no better one to send.
//! - **Nothing is left on the table.** No other assignment makes someone better off without
//!   making someone else worse off.

use alloc::vec;
use alloc::vec::Vec;

/// The most lots one trader may rank.
pub const MAX_WANTS: usize = 8;

/// An empty place in a ranking.
pub const NOBODY: u16 = u16::MAX;

/// One trader's ranking, by index: the traders whose lots they want, best first, padded with
/// [`NOBODY`]. It must not name the trader itself, nor anyone twice. Anything it does not name is
/// worse than the trader's own lot.
pub type Ranking = [u16; MAX_WANTS];

/// For each trader, the index of the trader whose lot they get: their own index if they keep
/// their own lot.
///
/// `rankings[i]` is trader `i`'s ranking. There must be fewer than [`NOBODY`] traders.
///
/// Each trader is put on the path once and taken off it once, in the cycle they leave with, and
/// each pointer only moves down its ranking. So this is linear in the size of the rankings, and
/// it allocates four arrays of `rankings.len()` entries, once, up front.
pub fn top_trading_cycles(rankings: &[Ranking]) -> Vec<u16> {
    let n = rankings.len();
    assert!(n < NOBODY as usize);

    // `gets[i]` stays NOBODY while trader `i` is still on the table.
    let mut gets = vec![NOBODY; n];
    // Each trader's cursor: how far down its ranking its pointer has moved.
    let mut cursors = vec![0u8; n];
    // The pointers followed so far, and whether each trader is on that path.
    let mut path: Vec<u16> = Vec::with_capacity(n);
    let mut on_path = vec![false; n];

    for start in 0..n {
        if gets[start] != NOBODY {
            continue;
        }
        path.push(start as u16);
        on_path[start] = true;

        while let Some(&last) = path.last() {
            let to = points_at(rankings, &mut cursors, &gets, last);
            if !on_path[to as usize] {
                path.push(to);
                on_path[to as usize] = true;
                continue;
            }

            // `to` is on the path, so the path from `to` to its end is a cycle: each trader on it
            // points at the next, and the last points back at `to`. Each takes the lot of the one
            // it points at. The traders before `to` stay on the path; the last of them points at
            // someone who has just left, and points again on the next turn round the loop.
            let mut takes = to;
            loop {
                let member = path.pop().expect("a cycle is on the path");
                on_path[member as usize] = false;
                gets[member as usize] = takes;
                takes = member;
                if member == to {
                    break;
                }
            }
        }
    }

    gets
}

// The trader whose lot `trader` wants most of those still on the table, or `trader` itself.
fn points_at(rankings: &[Ranking], cursors: &mut [u8], gets: &[u16], trader: u16) -> u16 {
    let i = trader as usize;
    while (cursors[i] as usize) < MAX_WANTS {
        let wanted = rankings[i][cursors[i] as usize];
        if wanted == NOBODY {
            break;
        }
        if gets[wanted as usize] == NOBODY {
            return wanted;
        }
        cursors[i] += 1;
    }
    trader
}
