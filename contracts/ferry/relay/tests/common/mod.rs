//! What the tests share: Bitcoin's first blocks, and a miner, Merkle trees and transactions
//! written apart from the contract's, with the `sha2` crate.
#![allow(dead_code)]

use ferry_relay::bitcoin::RawHeader;
use ferry_relay::{Checkpoint, Rules};
use sha2::{Digest, Sha256};
use thruput_sdk::{DbConflictCode, DbConflictResult, SHA256Hash, TryCommitResult, VecM};

/// SHA-256 twice.
pub fn sha256d(bytes: &[u8]) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(Sha256::digest(bytes)).into())
}

/// A hash from its hex digits as an explorer prints them: reversed.
pub fn displayed(hex: &str) -> SHA256Hash {
    let mut bytes: [u8; 32] = hex::decode(hex).unwrap().try_into().unwrap();
    bytes.reverse();
    SHA256Hash::new(bytes)
}

pub fn header_from_hex(hex: &str) -> RawHeader {
    hex::decode(hex).unwrap().try_into().unwrap()
}

/// The conflicts a transaction that failed to commit met.
pub fn conflicts(result: TryCommitResult) -> Vec<DbConflictCode> {
    match result {
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticAll {
            conflicts,
        }) => conflicts.iter().map(|c| c.code).collect(),
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticFirst {
            first,
        }) => vec![first.code],
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/////////////////////// Bitcoin's first blocks ///////////////////////////////////////////////////

/// The headers of Bitcoin's blocks 0 to 5, as mainnet serialized them. Each one's hash, which the
/// comment gives, is below the target `0x1d00ffff`: proof of work makes the data check itself.
pub const MAINNET: [&str; 6] = [
    // 0: 000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f
    "0100000000000000000000000000000000000000000000000000000000000000000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a29ab5f49ffff001d1dac2b7c",
    // 1: 00000000839a8e6886ab5951d76f411475428afc90947ee320161bbf18eb6048
    "010000006fe28c0ab6f1b372c1a6a246ae63f74f931e8365e15a089c68d6190000000000982051fd1e4ba744bbbe680e1fee14677ba1a3c3540bf7b1cdb606e857233e0e61bc6649ffff001d01e36299",
    // 2: 000000006a625f06636b8bb6ac7b960a8d03705d1ace08b1a19da3fdcc99ddbd
    "010000004860eb18bf1b1620e37e9490fc8a427514416fd75159ab86688e9a8300000000d5fdcc541e25de1c7a5addedf24858b8bb665c9f36ef744ee42c316022c90f9bb0bc6649ffff001d08d2bd61",
    // 3: 0000000082b5015589a3fdf2d4baff403e6f0be035a5d9742c1cae6295464449
    "01000000bddd99ccfda39da1b108ce1a5d70038d0a967bacb68b6b63065f626a0000000044f672226090d85db9a9f2fbfe5f0f9609b387af7be5b7fbb7a1767c831c9e995dbe6649ffff001d05e0ed6d",
    // 4: 000000004ebadb55ee9096c9a2f8880e09da59c0d68b1c228da88e48844a1485
    "010000004944469562ae1c2c74d9a535e00b6f3e40ffbad4f2fda3895501b582000000007a06ea98cd40ba2e3288262b28638cec5337c1456aaf5eedc8e9e5a20f062bdf8cc16649ffff001d2bfee0a9",
    // 5: 000000009b7262315dbf071787ad3656097b892abffd1f95a1a022f896f533fc
    "0100000085144a84488ea88d221c8bd6c059da090e88f8a2c99690ee55dbba4e00000000e11c48fecdd9e72510ca84f023370c9a38bf91ac5cae88019bee94d24528526344c36649ffff001d1d03e477",
];

pub const MAINNET_HASHES: [&str; 6] = [
    "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f",
    "00000000839a8e6886ab5951d76f411475428afc90947ee320161bbf18eb6048",
    "000000006a625f06636b8bb6ac7b960a8d03705d1ace08b1a19da3fdcc99ddbd",
    "0000000082b5015589a3fdf2d4baff403e6f0be035a5d9742c1cae6295464449",
    "000000004ebadb55ee9096c9a2f8880e09da59c0d68b1c228da88e48844a1485",
    "000000009b7262315dbf071787ad3656097b892abffd1f95a1a022f896f533fc",
];

/// The genesis block's coinbase, whose txid is the block's Merkle root. Its input quotes The Times
/// of 3 January 2009, and its output pays 50 bitcoin to a key.
pub const GENESIS_COINBASE: &str = concat!(
    "01000000",
    "01",
    "0000000000000000000000000000000000000000000000000000000000000000ffffffff",
    "4d04ffff001d0104455468652054696d65732030332f4a616e2f32303039204368616e63656c6c6f72206f6e2062",
    "72696e6b206f66207365636f6e64206261696c6f757420666f722062616e6b73",
    "ffffffff",
    "01",
    "00f2052a01000000",
    "434104678afdb0fe5548271967f1a67130b7105cd6a828e03909a67962e0ea1f61deb649f6bc3f4cef38c4f35504e5",
    "1ec112de5c384df7ba0b8d578a4c702b6bf11d5fac",
    "00000000",
);

pub const GENESIS_TXID: &str = "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b";

/// Mainnet's rules.
pub fn mainnet() -> Rules {
    Rules {
        pow_limit: 0x1d00ffff,
        retarget: true,
    }
}

/// The genesis block as a checkpoint.
pub fn genesis() -> Checkpoint {
    let header = header_from_hex(MAINNET[0]);
    Checkpoint {
        header,
        height: 0,
        period_start: time_of(&header),
        previous: VecM(vec![]),
    }
}

/////////////////////// Test chains //////////////////////////////////////////////////////////////

/// Regtest's limit, which half of all hashes meet.
pub const EASY: u32 = 0x207fffff;

/// A test chain's rules: regtest's limit, and a fixed target, as on regtest.
pub fn regtest() -> Rules {
    Rules {
        pow_limit: EASY,
        retarget: false,
    }
}

/// A test chain's rules: regtest's limit, with mainnet's retarget.
pub fn retargeting() -> Rules {
    Rules {
        pow_limit: EASY,
        retarget: true,
    }
}

/// When the test chains' first block was mined: a little before the chain's clock in the tests.
pub const ORIGIN: u32 = 1_900_000_000;

pub fn time_of(header: &RawHeader) -> u32 {
    u32::from_le_bytes(header[68..72].try_into().unwrap())
}

pub fn bits_of(header: &RawHeader) -> u32 {
    u32::from_le_bytes(header[72..76].try_into().unwrap())
}

pub fn prev_of(header: &RawHeader) -> SHA256Hash {
    SHA256Hash::new(header[4..36].try_into().unwrap())
}

/// The target `bits` encode, as 32 big-endian bytes, for the encodings these tests use.
fn target_bytes(bits: u32) -> [u8; 32] {
    let size = (bits >> 24) as usize;
    let word = (bits & 0x007f_ffff).to_be_bytes();
    let mut target = [0u8; 32];
    for (i, byte) in word[1..].iter().enumerate() {
        target[32 - size + i] = *byte;
    }
    target
}

/// Whether a header's hash is at most the target its bits encode.
pub fn meets(header: &RawHeader) -> bool {
    let mut hash = *sha256d(header);
    hash.reverse();
    hash <= target_bytes(bits_of(header))
}

fn assemble(prev: &SHA256Hash, root: &SHA256Hash, time: u32, bits: u32, nonce: u32) -> RawHeader {
    let mut raw = [0u8; 80];
    raw[0..4].copy_from_slice(&4u32.to_le_bytes());
    raw[4..36].copy_from_slice(&**prev);
    raw[36..68].copy_from_slice(&**root);
    raw[68..72].copy_from_slice(&time.to_le_bytes());
    raw[72..76].copy_from_slice(&bits.to_le_bytes());
    raw[76..80].copy_from_slice(&nonce.to_le_bytes());
    raw
}

/// A header on `prev`, with the first nonce that meets its target.
pub fn mine(prev: &SHA256Hash, root: &SHA256Hash, time: u32, bits: u32) -> RawHeader {
    (0..)
        .map(|nonce| assemble(prev, root, time, bits, nonce))
        .find(meets)
        .unwrap()
}

/// A header on `prev`, with the first nonce that misses its target.
pub fn mine_badly(prev: &SHA256Hash, root: &SHA256Hash, time: u32, bits: u32) -> RawHeader {
    (0..)
        .map(|nonce| assemble(prev, root, time, bits, nonce))
        .find(|header| !meets(header))
        .unwrap()
}

/// A Merkle root no other test block has: the hash of `branch` and `height`.
pub fn filler_root(branch: &str, height: u32) -> SHA256Hash {
    sha256d(format!("{branch}/{height}").as_bytes())
}

/// The start of a test chain: a block at `height` and time [`ORIGIN`], at the easiest target, as a
/// checkpoint. Below the start of its period, its times are a minute apart.
pub fn test_checkpoint(height: u32) -> Checkpoint {
    let header = mine(
        &SHA256Hash::new([0; 32]),
        &filler_root("checkpoint", height),
        ORIGIN,
        EASY,
    );
    let in_period = height % 2016;
    let previous = (1..=height.min(10))
        .rev()
        .map(|back| ORIGIN - 60 * back)
        .collect();
    Checkpoint {
        header,
        height,
        period_start: ORIGIN - 60 * in_period,
        previous: VecM(previous),
    }
}

/// A chain of `n` headers on `parent`, at a fixed target, `spacing` seconds apart. `branch` names
/// it, so two chains on one parent differ.
pub fn extend(parent: &RawHeader, n: usize, spacing: u32, branch: &str) -> Vec<RawHeader> {
    let mut headers: Vec<RawHeader> = Vec::with_capacity(n);
    for i in 0..n {
        let last = headers.last().unwrap_or(parent);
        let time = time_of(last) + spacing;
        let root = filler_root(branch, i as u32 + time);
        headers.push(mine(&sha256d(last), &root, time, bits_of(last)));
    }
    headers
}

/////////////////////// Merkle trees /////////////////////////////////////////////////////////////

/// A block's Merkle root, and each transaction's branch, as Bitcoin builds them: a level with an
/// odd number of hashes pairs its last with itself.
pub fn merkle_tree(txids: &[SHA256Hash]) -> (SHA256Hash, Vec<Vec<SHA256Hash>>) {
    let mut branches = vec![vec![]; txids.len()];
    let mut positions: Vec<usize> = (0..txids.len()).collect();
    let mut level = txids.to_vec();
    while level.len() > 1 {
        if level.len() % 2 == 1 {
            level.push(*level.last().unwrap());
        }
        for (tx, position) in positions.iter_mut().enumerate() {
            branches[tx].push(level[*position ^ 1]);
            *position /= 2;
        }
        level = level
            .chunks(2)
            .map(|pair| sha256d(&[*pair[0], *pair[1]].concat()))
            .collect();
    }
    (level[0], branches)
}

/////////////////////// Transactions /////////////////////////////////////////////////////////////

/// A Bitcoin transaction, serialized without witnesses, that spends `inputs` made-up outputs and
/// pays `outputs`: satoshis, and the script that locks them.
pub fn transaction(inputs: u8, outputs: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut tx = 2u32.to_le_bytes().to_vec();
    tx.push(inputs);
    for i in 0..inputs {
        tx.extend_from_slice(&*sha256d(&[i]));
        tx.extend_from_slice(&0u32.to_le_bytes());
        // A P2WPKH input's script is empty without its witness.
        tx.push(0);
        tx.extend_from_slice(&0xffff_fffdu32.to_le_bytes());
    }
    tx.push(outputs.len() as u8);
    for (value, script) in outputs {
        tx.extend_from_slice(&value.to_le_bytes());
        tx.push(script.len() as u8);
        tx.extend_from_slice(script);
    }
    tx.extend_from_slice(&0u32.to_le_bytes());
    tx
}

/// A P2WPKH output script for a made-up key: `OP_0`, then a push of 20 bytes.
pub fn p2wpkh(name: &str) -> Vec<u8> {
    let mut script = vec![0x00, 0x14];
    script.extend_from_slice(&sha256d(name.as_bytes())[..20]);
    script
}

/// An `OP_RETURN` output script carrying `data`.
pub fn op_return(data: &[u8]) -> Vec<u8> {
    let mut script = vec![0x6a, data.len() as u8];
    script.extend_from_slice(data);
    script
}
