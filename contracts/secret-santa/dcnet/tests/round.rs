//! A round among five members, with stand-in shared secrets: the pads cancel, the sums solve to
//! the messages, and one jammer makes them unsolvable.

use curve25519_dalek::scalar::Scalar;
use dcnet::{Peer, contribution, is_contribution, join, solve, split, sums_match};
use sha2::{Digest, Sha256};

fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

// The secret members `i` and `j` share. A real one comes from a key exchange; any value both can
// compute does here.
fn shared(i: usize, j: usize) -> [u8; 32] {
    let (lo, hi) = (i.min(j) as u8, i.max(j) as u8);
    sha256(&[lo, hi])
}

fn peers(i: usize, n: usize) -> Vec<Peer> {
    (0..n)
        .filter(|&j| j != i)
        .map(|j| Peer {
            shared: shared(i, j),
            adds: i < j,
        })
        .collect()
}

fn message(i: usize) -> Scalar {
    Scalar::from_bytes_mod_order(sha256(&[0xee, i as u8]))
}

// Add up the members' posts the way a contract does: limb by limb, in integer counters.
fn sums(posts: &[Vec<Scalar>]) -> Vec<Scalar> {
    let n = posts[0].len();
    (0..n)
        .map(|slot| {
            let mut limbs = [0u128; dcnet::LIMBS];
            for post in posts {
                for (total, limb) in limbs.iter_mut().zip(split(&post[slot])) {
                    *total += limb;
                }
            }
            join(limbs)
        })
        .collect()
}

const SESSION: [u8; 32] = [7; 32];

#[test]
fn the_pads_cancel_and_the_sums_solve_to_the_messages() {
    let n = 5;
    let posts: Vec<_> = (0..n)
        .map(|i| contribution(&sha256, &SESSION, message(i), n, &peers(i, n)))
        .collect();
    for (i, post) in posts.iter().enumerate() {
        assert!(is_contribution(
            &sha256,
            &SESSION,
            message(i),
            post,
            &peers(i, n)
        ));
        assert!(!is_contribution(
            &sha256,
            &SESSION,
            message(i + 1),
            post,
            &peers(i, n)
        ));
    }

    let totals = sums(&posts);
    let mut expected: Vec<_> = (0..n).map(message).collect();
    expected.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    assert!(sums_match(&expected, &totals));
    assert_eq!(solve(&totals), Some(expected));
}

#[test]
fn a_jammed_round_does_not_solve() {
    let n = 5;
    let mut posts: Vec<_> = (0..n)
        .map(|i| contribution(&sha256, &SESSION, message(i), n, &peers(i, n)))
        .collect();
    // Member 2 adds one to its last slot: no longer the powers of any one message.
    posts[2][n - 1] += Scalar::ONE;
    assert!(!is_contribution(
        &sha256,
        &SESSION,
        message(2),
        &posts[2],
        &peers(2, n)
    ));
    assert_eq!(solve(&sums(&posts)), None);
}
