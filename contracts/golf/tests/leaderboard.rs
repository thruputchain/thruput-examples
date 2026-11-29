//! The leaderboard on its own, in a contract's storage: posts that land together, and the lowest
//! score found afterwards.

use golf::leaderboard::{Leaderboard, MAX_SCORE};
use std::sync::{Arc, Mutex};
use thruput_sdk::storage::{Keypath, Node};
use thruput_sdk::*;

const ADDR: ContractAddress = ContractAddress::new([7u8; 32]);

fn board() -> Node<Leaderboard> {
    Keypath::default().into()
}

// Post `scores` from one transaction, executed before any other in its block commits.
fn posting(env: &TestEnvironmentHandle, scores: Vec<u32>) -> MockTransactionHandler {
    let mut tx = env.transaction().build();
    tx.call(&ADDR)
        .run(move || {
            let mut board = board();
            for score in &scores {
                board.post(*score);
            }
        })
        .assert_success();
    tx
}

fn lowest(env: &TestEnvironmentHandle) -> Option<(u32, u32)> {
    let out = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(&ADDR)
            .run(move || *slot.lock().unwrap() = board().lowest())
    })
    .assert_success();
    out.lock().unwrap().take()
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }
}

#[test]
fn an_empty_board_has_no_lowest() {
    let env = TestEnvironment::no_cost();
    assert_eq!(lowest(&env), None);
}

// Forty transactions post in one block, every one of them before any commits, and every one of
// them commits: posts only add to counts. Afterwards the walk finds the lowest score, and how
// many times it was posted, however the scores spread across the tree.
#[test]
fn posts_from_one_block_merge_and_the_lowest_is_found() {
    let mut rng = Rng(0x601f);
    for round in 0..20 {
        let env = TestEnvironment::no_cost();
        // Some rounds spread scores over the whole range; others crowd them into a few low bits,
        // so that many share prefixes and the lowest is posted more than once.
        let mask = if round % 2 == 0 { MAX_SCORE } else { 0x3f };
        let batches: Vec<Vec<u32>> = (0..40)
            .map(|_| (0..5).map(|_| rng.next() & mask).collect())
            .collect();

        let mut pending: Vec<_> = batches.iter().map(|b| posting(&env, b.clone())).collect();
        for tx in &mut pending {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(pending);
        env.advance_block();

        let all: Vec<u32> = batches.concat();
        let min = *all.iter().min().unwrap();
        let times = all.iter().filter(|s| **s == min).count() as u32;
        assert_eq!(lowest(&env), Some((min, times)), "round {round}");
    }
}

// The ends of the range: the walk takes the first child at every level for 0, and the last for
// the highest score.
#[test]
fn the_ends_of_the_range_are_scores() {
    let env = TestEnvironment::no_cost();
    let mut tx = posting(&env, vec![MAX_SCORE, MAX_SCORE]);
    assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    drop(tx);
    env.advance_block();
    assert_eq!(lowest(&env), Some((MAX_SCORE, 2)));

    let mut tx = posting(&env, vec![0]);
    assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    drop(tx);
    env.advance_block();
    assert_eq!(lowest(&env), Some((0, 1)));
}
