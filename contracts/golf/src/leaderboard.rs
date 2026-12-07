//! A leaderboard that a crowd can post to in one block, and whose lowest score is found later in a
//! bounded walk.
//!
//! Keeping the best score as a value would make every post that improves on it a write to one
//! key. Two such posts in a block would conflict, and one would be left out. A post that lost
//! that race in the last block before a deadline would be lost for good, and a rival could cause
//! that on purpose by posting a worse score of their own in the same block.
//!
//! So nothing here holds the best score. A post only adds to counts, and additions to a count
//! merge, so any number of posts land in a block together. The counts form a tree over the
//! scores: each node counts the posts whose scores start with its digits, six bits at a time.
//! [`Leaderboard::lowest`] walks down from the top, taking the first child with a nonzero count at
//! each level. That is at most [`FANOUT`] reads per level, and [`LEVELS`] levels, whatever was
//! posted.

use thruput_sdk::storage::{Balance, Map};

/// The bits of a score that each level of the tree adds.
const DIGIT_BITS: u32 = 6;

/// The children of a node: the values one digit can take.
pub const FANOUT: u32 = 1 << DIGIT_BITS;

/// The levels of the tree, from the top digit of a score down to the whole score.
pub const LEVELS: u32 = 5;

/// The bits of a score.
pub const SCORE_BITS: u32 = DIGIT_BITS * LEVELS;

/// The highest score the leaderboard can count.
pub const MAX_SCORE: u32 = (1 << SCORE_BITS) - 1;

/// Scores, lower is better.
#[thruput_sdk::storage]
pub struct Leaderboard {
    // For each level and each prefix of a score that long: how many posted scores start with it.
    // The prefixes at level `LEVELS` are whole scores.
    counts: Map<(u32, u32), Balance>,
}

/// The first `level` digits of `score`.
fn prefix(score: u32, level: u32) -> u32 {
    score >> (DIGIT_BITS * (LEVELS - level))
}

impl Leaderboard {
    /// Count `score`, which is at most [`MAX_SCORE`]. Touches one count at each level, and reads
    /// none of them, so concurrent posts merge.
    pub fn post(&mut self, score: u32) {
        for level in 1..=LEVELS {
            self.counts
                .at_mut(&(level, prefix(score, level)))
                .lazy_increase(1);
        }
    }

    /// The lowest score posted, and how many times it was posted. `None` if nothing was.
    ///
    /// At most `FANOUT * LEVELS` reads. Read it once the posts have stopped: it sees the counts as
    /// of the block's start, as every read does.
    pub fn lowest(&self) -> Option<(u32, u32)> {
        let mut node = 0;
        for level in 1..=LEVELS {
            let mut children = (node << DIGIT_BITS)..((node + 1) << DIGIT_BITS);
            node = children.find(|&child| self.count(level, child) > 0)?;
        }
        Some((node, self.count(LEVELS, node)))
    }

    fn count(&self, level: u32, node: u32) -> u32 {
        let count = self.counts.at(&(level, node)).get();
        u32::try_from(count).unwrap_or(u32::MAX)
    }
}
