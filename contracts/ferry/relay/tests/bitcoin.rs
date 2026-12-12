//! The Bitcoin encodings, against Bitcoin's own blocks and Bitcoin Core's test vectors.

mod common;

use common::*;
use ferry_relay::bitcoin::*;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

// Run `f` in a call frame, where the host answers SHA-256 and `U256` division, and return what it
// returns.
fn within<T: Send + 'static>(f: impl FnOnce() -> T) -> T {
    let env = TestEnvironment::no_cost();
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(&ContractAddress::named("tester"))
            .run(AssertUnwindSafe(move || {
                *sink.lock().unwrap() = Some(f());
            }))
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

fn u(hex: &str) -> U256 {
    let padded = format!("{hex:0>64}");
    U256::from_be_bytes(::hex::decode(padded).unwrap().try_into().unwrap())
}

/////////////////////// Headers ////////////////////////////////////////////////////////////////

#[test]
fn bitcoins_first_blocks_link_and_meet_their_targets() {
    within(|| {
        let mut prev = SHA256Hash::new([0; 32]);
        for (raw, hash) in MAINNET.iter().zip(MAINNET_HASHES) {
            let raw = header_from_hex(raw);
            let header = Header::parse(&raw);
            assert_eq!(header.to_bytes(), raw);
            assert_eq!(hash256(&raw), displayed(hash));
            assert_eq!(header.prev, prev);
            assert_eq!(header.bits, 0x1d00ffff);
            assert!(as_number(&hash256(&raw)) <= target(header.bits).unwrap());
            prev = hash256(&raw);
        }
        let genesis = Header::parse(&header_from_hex(MAINNET[0]));
        assert_eq!(genesis.merkle_root, displayed(GENESIS_TXID));
        assert_eq!(genesis.time, 1_231_006_505);
    });
}

// Core's `arith_uint256` tests of `SetCompact` and `GetCompact`.
#[test]
fn compact_targets_decode_and_encode_as_in_core() {
    within(|| {
        assert_eq!(target(0x1d00ffff), Some(u("ffff") << 208));
        for zero in [
            0, 0x00123456, 0x01003456, 0x02000056, 0x03000000, 0x04000000,
        ] {
            assert_eq!(target(zero), None, "{zero:#x} is zero");
        }
        assert_eq!(target(0x01123456), Some(u("12")));
        assert_eq!(compact(u("12")), 0x01120000);
        assert_eq!(target(0x02123456), Some(u("1234")));
        assert_eq!(target(0x05009234), Some(u("92340000")));
        assert_eq!(compact(u("92340000")), 0x05009234);
        assert_eq!(target(0x20123456), Some(u("123456") << 232));
        assert_eq!(compact(u("123456") << 232), 0x20123456);
        // The sign bit set on a nonzero number.
        assert_eq!(target(0x04923456), None);
        assert_eq!(target(0x01fedcba), None);
        // Past 256 bits.
        assert_eq!(target(0xff123456), None);
        assert_eq!(target(0x21010000), None);
        // A leading byte of 0x80 or more moves up a byte, to stay clear of the sign.
        assert_eq!(compact(u("80")), 0x02008000);
    });
}

#[test]
fn work_is_the_expected_number_of_hashes() {
    within(|| {
        // The genesis block's chainwork, as Core reports it.
        assert_eq!(work(target(0x1d00ffff).unwrap()), u("100010001"));
        // Half of all hashes meet regtest's limit.
        assert_eq!(work(target(EASY).unwrap()), U256::from_u32(2));
    });
}

// Core's `pow_tests`: four retargets of mainnet's history.
#[test]
fn retargets_match_cores_vectors() {
    within(|| {
        let limit = target(0x1d00ffff).unwrap();
        // Blocks 30240 to 32255: a little faster than two weeks.
        assert_eq!(
            retarget(0x1d00ffff, 1_261_130_161, 1_262_152_739, limit),
            0x1d00d86a
        );
        // Blocks 0 to 2015: slower, and the limit holds.
        assert_eq!(
            retarget(0x1d00ffff, 1_231_006_505, 1_233_061_996, limit),
            0x1d00ffff
        );
        // Blocks 66528 to 68543: far faster, and the target falls by four, no more.
        assert_eq!(
            retarget(0x1c05a3f4, 1_279_008_237, 1_279_297_671, limit),
            0x1c0168fd
        );
        // Blocks 46368 to 48383: far slower, and the target rises by four, no more.
        assert_eq!(
            retarget(0x1c387f6f, 1_263_163_443, 1_269_211_443, limit),
            0x1d00e1fd
        );
    });
}

#[test]
fn retargets_on_a_test_chain_stop_at_the_limit() {
    within(|| {
        let limit = target(EASY).unwrap();
        let minutes = 2015 * 60;
        let hours = 2015 * 60 * 60;
        assert_eq!(retarget(EASY, 0, minutes, limit), 0x201fffff);
        assert_eq!(retarget(0x201fffff, 0, hours, limit), 0x207ffffc);
        assert_eq!(retarget(EASY, 0, hours, limit), EASY);
        assert_eq!(retarget(EASY, 0, TARGET_TIMESPAN / 2, limit), 0x203fffff);
        assert_eq!(retarget(0x201fffff, 0, TARGET_TIMESPAN, limit), 0x201fffff);
    });
}

#[test]
fn the_median_is_the_middle_time_or_the_later_of_two() {
    assert_eq!(median(&[5, 1, 9, 3, 7, 11, 2, 10, 4, 8, 6]), 6);
    assert_eq!(median(&[42]), 42);
    assert_eq!(median(&[20, 10]), 20);
    assert_eq!(median(&[4, 1, 3, 2]), 3);
}

/////////////////////// Merkle branches ////////////////////////////////////////////////////////

// Block 170 holds the first payment from one person to another, besides its coinbase.
#[test]
fn block_170s_root_is_its_two_transactions() {
    let coinbase = displayed("b1fea52486ce0c62bb442b530a3f0132b826c74e473d1f2c220bfa78111c5082");
    let payment = displayed("f4184fc596403b9d638783cf57adfe4c75c605f6356fbc91338530e9831e9e16");
    let root = displayed("7dac2c5666815c17a3b36427de37bb9d2e2c5ccec3f8633eb91a4205cb4c10ff");
    within(move || {
        assert_eq!(merkle_root(&payment, &[coinbase], 1), Some(root));
        assert_eq!(merkle_root(&coinbase, &[payment], 0), Some(root));
        assert_ne!(merkle_root(&payment, &[coinbase], 0), Some(root));
        // An index with a bit above the branch's one level.
        assert_eq!(merkle_root(&payment, &[coinbase], 3), None);
    });
}

#[test]
fn every_branch_of_a_tree_leads_to_its_root() {
    for n in [1, 2, 3, 5, 8, 13] {
        let txids: Vec<_> = (0..n).map(|i: u8| sha256d(&[i])).collect();
        let (root, branches) = merkle_tree(&txids);
        within(move || {
            for (i, (txid, branch)) in txids.iter().zip(&branches).enumerate() {
                assert_eq!(
                    merkle_root(txid, branch, i as u32),
                    Some(root),
                    "{i} of {n}"
                );
            }
        });
    }
}

/////////////////////// Transactions ///////////////////////////////////////////////////////////

#[test]
fn the_genesis_coinbase_pays_fifty_bitcoin_to_a_key() {
    let tx = hex::decode(GENESIS_COINBASE).unwrap();
    within(move || {
        assert_eq!(hash256(&tx), displayed(GENESIS_TXID));
        let paid: Vec<_> = outputs(&tx).unwrap().collect();
        assert_eq!(paid.len(), 1);
        assert_eq!(paid[0].value, 50 * 100_000_000);
        // Pay to public key: a push of 65 bytes, then OP_CHECKSIG.
        assert_eq!(paid[0].script.len(), 67);
        assert_eq!(paid[0].script[0], 65);
        assert_eq!(paid[0].script[66], 0xac);
    });
}

#[test]
fn outputs_come_back_in_order() {
    let tx = transaction(
        3,
        &[
            (1_000, p2wpkh("seller")),
            (0, op_return(&[7; 32])),
            (5, vec![]),
        ],
    );
    let paid: Vec<_> = outputs(&tx)
        .unwrap()
        .map(|o| (o.value, o.script.to_vec()))
        .collect();
    assert_eq!(
        paid,
        [
            (1_000, p2wpkh("seller")),
            (0, op_return(&[7; 32])),
            (5, vec![])
        ]
    );
}

#[test]
fn malformed_transactions_have_no_outputs() {
    let tx = transaction(1, &[(1_000, p2wpkh("seller"))]);
    assert!(outputs(&tx).is_some());
    assert!(outputs(&tx[..tx.len() - 1]).is_none(), "cut short");
    assert!(
        outputs(&[tx.clone(), vec![0]].concat()).is_none(),
        "a byte left over"
    );
    assert!(
        outputs(&transaction(0, &[(1_000, p2wpkh("seller"))])).is_none(),
        "no inputs"
    );
    assert!(outputs(&transaction(1, &[])).is_none(), "no outputs");

    // With witnesses: a marker of no inputs, then a flag.
    let mut witnessed = tx[..4].to_vec();
    witnessed.extend_from_slice(&[0x00, 0x01]);
    witnessed.extend_from_slice(&tx[4..]);
    assert!(outputs(&witnessed).is_none(), "serialized with witnesses");

    // One input, written as three bytes instead of one.
    let mut long = tx[..4].to_vec();
    long.extend_from_slice(&[0xfd, 0x01, 0x00]);
    long.extend_from_slice(&tx[5..]);
    assert!(
        outputs(&long).is_none(),
        "a count written longer than it needs"
    );
}

// A 64-byte transaction could be an inner node of a Merkle tree: CVE-2017-12842.
#[test]
fn a_64_byte_transaction_is_refused() {
    let script = |n: usize| vec![0x51; n];
    assert_eq!(transaction(1, &[(0, script(4))]).len(), 64);
    assert!(outputs(&transaction(1, &[(0, script(4))])).is_none());
    assert!(outputs(&transaction(1, &[(0, script(3))])).is_some());
    assert!(outputs(&transaction(1, &[(0, script(5))])).is_some());
}
