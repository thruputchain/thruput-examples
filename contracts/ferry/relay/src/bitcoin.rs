//! Bitcoin, as a light client needs it: block headers and their proof of work, the retarget every
//! 2016 blocks, Merkle branches, and the outputs of a transaction.
//!
//! Pure, apart from SHA-256 and `U256` division, which the host answers, so a client off the chain
//! can use it too. Each function follows Bitcoin Core, and says where.
//!
//! Hashes are in the byte order SHA-256 produces, which is how Bitcoin serializes them. Explorers
//! print block hashes and txids the other way round.

use thruput_sdk::crypto::sha256;
use thruput_sdk::{SHA256Hash, U256};

/// A block header, as Bitcoin serializes it.
pub type RawHeader = [u8; 80];

/// Blocks in a retarget period. The target changes only at a height that is a multiple of this.
pub const RETARGET_INTERVAL: u32 = 2016;

/// The seconds a retarget period should take: two weeks.
pub const TARGET_TIMESPAN: u32 = 14 * 24 * 60 * 60;

/// How far ahead of the chain's clock a header's time may be: two hours. Core's
/// `MAX_FUTURE_BLOCK_TIME`, measured against the network's time.
pub const MAX_FUTURE_SECS: u32 = 2 * 60 * 60;

/// How many earlier blocks a header's time is checked against: their median is the median time
/// past, and the header's time must be later. Core's `nMedianTimeSpan`.
pub const MEDIAN_SPAN: usize = 11;

/// SHA-256 twice. A block's hash is this of its header, and a transaction's id this of its
/// serialization without witnesses.
pub fn hash256(bytes: &[u8]) -> SHA256Hash {
    sha256(&*sha256(bytes))
}

/// A block header's fields.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Header {
    pub version: u32,
    pub prev: SHA256Hash,
    pub merkle_root: SHA256Hash,
    /// Seconds since the Unix epoch, as the miner claims.
    pub time: u32,
    /// The target the block's hash must not exceed, in compact form: see [`target`].
    pub bits: u32,
    pub nonce: u32,
}

fn le_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn hash_at(bytes: &[u8]) -> SHA256Hash {
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&bytes[..32]);
    SHA256Hash::new(hash)
}

impl Header {
    pub fn parse(raw: &RawHeader) -> Self {
        Self {
            version: le_u32(&raw[0..]),
            prev: hash_at(&raw[4..]),
            merkle_root: hash_at(&raw[36..]),
            time: le_u32(&raw[68..]),
            bits: le_u32(&raw[72..]),
            nonce: le_u32(&raw[76..]),
        }
    }

    pub fn to_bytes(&self) -> RawHeader {
        let mut raw = [0u8; 80];
        raw[0..4].copy_from_slice(&self.version.to_le_bytes());
        raw[4..36].copy_from_slice(&*self.prev);
        raw[36..68].copy_from_slice(&*self.merkle_root);
        raw[68..72].copy_from_slice(&self.time.to_le_bytes());
        raw[72..76].copy_from_slice(&self.bits.to_le_bytes());
        raw[76..80].copy_from_slice(&self.nonce.to_le_bytes());
        raw
    }
}

/// A hash read as a number, as Bitcoin compares it with a target: little-endian.
pub fn as_number(hash: &SHA256Hash) -> U256 {
    let mut bytes = **hash;
    bytes.reverse();
    U256::from_be_bytes(bytes)
}

/// The target `bits` encode, or `None` if they encode a negative number, zero, or a number past
/// 256 bits: the cases Core's `CheckProofOfWork` refuses.
///
/// The top byte is a length in bytes, and the low 23 bits the number's leading digits: the target
/// is `word · 256^(size - 3)`. Core's `arith_uint256::SetCompact`.
pub fn target(bits: u32) -> Option<U256> {
    let size = bits >> 24;
    let word = bits & 0x007f_ffff;
    let negative = word != 0 && bits & 0x0080_0000 != 0;
    let overflow =
        word != 0 && (size > 34 || (word > 0xff && size > 33) || (word > 0xffff && size > 32));
    if negative || overflow {
        return None;
    }
    let target = if size <= 3 {
        U256::from_u32(word >> (8 * (3 - size)))
    } else {
        U256::from_u32(word) << (8 * (size - 3))
    };
    (!target.is_zero()).then_some(target)
}

/// `target` in compact form, rounded down to its three leading bytes. Core's
/// `arith_uint256::GetCompact`.
pub fn compact(target: U256) -> u32 {
    let mut size = target.bit_len().div_ceil(8);
    let mut word = if size <= 3 {
        target.to_limbs()[0] << (8 * (3 - size))
    } else {
        (target >> (8 * (size - 3))).to_limbs()[0]
    };
    // The 24th bit is the sign: move a number that would set it down a byte.
    if word & 0x0080_0000 != 0 {
        word >>= 8;
        size += 1;
    }
    word | size << 24
}

/// The expected number of hashes it takes to find a block at `target`: `2^256 / (target + 1)`.
/// Core's `GetBlockProof`, which computes it this way because `2^256` does not fit.
pub fn work(target: U256) -> U256 {
    !target / (target + U256::ONE) + U256::ONE
}

/// The compact target of the block at a multiple of [`RETARGET_INTERVAL`], from the period before
/// it: `bits` and `last`, the previous block's target and time, and `first`, the time of the
/// period's first block. Core's `CalculateNextWorkRequired`.
///
/// The target scales by how long the period took against two weeks, by at most four either way,
/// and never past `limit`. Like Core, it measures 2015 intervals, from the period's first block to
/// its last.
pub fn retarget(bits: u32, first: u32, last: u32, limit: U256) -> u32 {
    let span = (i64::from(last) - i64::from(first)).clamp(
        i64::from(TARGET_TIMESPAN / 4),
        i64::from(TARGET_TIMESPAN * 4),
    );
    let old = target(bits).unwrap_or(limit);
    // `span` fits in a u32 after the clamp. Core's product wraps at 256 bits for a limit above
    // about 2^233; mainnet's is 2^224, and a quotient past 256 bits is past any limit anyway.
    let new = U256::checked_mul_div(
        old,
        U256::from_u32(span as u32),
        U256::from_u32(TARGET_TIMESPAN),
    )
    .unwrap_or(limit);
    compact(new.min(limit))
}

/// The median of up to [`MEDIAN_SPAN`] block times: the one in the middle once sorted, or the
/// later of the middle two. Core's `CBlockIndex::GetMedianTimePast`.
pub fn median(times: &[u32]) -> u32 {
    let mut sorted = [0u32; MEDIAN_SPAN];
    let sorted = &mut sorted[..times.len()];
    sorted.copy_from_slice(times);
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

/// The Merkle root that `txid`, at position `index` in its block, leads to through `branch`: the
/// sibling at each level, from the leaves up. `None` if `index` has bits above the branch's
/// levels, so that one transaction has one position.
///
/// At each level, the low bit of what is left of `index` says whether the hash so far is the right
/// child (1) or the left (0).
pub fn merkle_root(txid: &SHA256Hash, branch: &[SHA256Hash], index: u32) -> Option<SHA256Hash> {
    if branch.len() < 32 && index >> branch.len() != 0 {
        return None;
    }
    let mut hash = *txid;
    let mut pair = [0u8; 64];
    for (level, sibling) in branch.iter().enumerate() {
        let (left, right) = if index >> level & 1 == 1 {
            (sibling, &hash)
        } else {
            (&hash, sibling)
        };
        pair[..32].copy_from_slice(&**left);
        pair[32..].copy_from_slice(&**right);
        hash = hash256(&pair);
    }
    Some(hash)
}

/////////////////////// Transactions ////////////////////////////////////////////////////////////

/// One output of a transaction: the satoshis it pays, and the script that locks them.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Output<'a> {
    pub value: u64,
    pub script: &'a [u8],
}

/// Reads a serialization from the front.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.bytes.len() {
            return None;
        }
        let (taken, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Some(taken)
    }

    fn u64(&mut self) -> Option<u64> {
        let bytes = self.take(8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    }

    /// A length or count: Core's `CompactSize`. One byte below 253, or a marker and two, four or
    /// eight bytes. Like Core, refuse a number written longer than it needs.
    fn compact_size(&mut self) -> Option<u64> {
        let first = self.take(1)?[0];
        let (n, least) = match first {
            0xfd => (
                u64::from(u16::from_le_bytes(self.take(2)?.try_into().ok()?)),
                0xfd,
            ),
            0xfe => (u64::from(le_u32(self.take(4)?)), 0x1_0000),
            0xff => (self.u64()?, 0x1_0000_0000),
            small => return Some(u64::from(small)),
        };
        (n >= least).then_some(n)
    }

    /// Bytes preceded by their length.
    fn var_bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.compact_size()?;
        self.take(usize::try_from(n).ok()?)
    }
}

/// A transaction's outputs, from a serialization [`outputs`] checked.
pub struct Outputs<'a> {
    reader: Reader<'a>,
    left: u64,
}

impl<'a> Iterator for Outputs<'a> {
    type Item = Output<'a>;

    fn next(&mut self) -> Option<Output<'a>> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        Some(Output {
            value: self.reader.u64()?,
            script: self.reader.var_bytes()?,
        })
    }
}

/// The outputs of `tx`, a transaction serialized without witnesses, as its id hashes it. `None`
/// unless `tx` is exactly one such transaction, with an input and an output.
///
/// A transaction of 64 bytes is refused. An inner node of a Merkle tree is two 32-byte hashes, so
/// a 64-byte transaction could be one, and a branch to it would prove a transaction no block holds
/// (CVE-2017-12842).
///
/// A serialization with witnesses starts with no inputs, then a flag: it is refused, for having no
/// inputs.
pub fn outputs(tx: &[u8]) -> Option<Outputs<'_>> {
    if tx.len() == 64 {
        return None;
    }
    let mut reader = Reader { bytes: tx };
    reader.take(4)?; // version
    let inputs = reader.compact_size()?;
    if inputs == 0 {
        return None;
    }
    for _ in 0..inputs {
        reader.take(36)?; // the output it spends: a txid and an index
        reader.var_bytes()?; // its script
        reader.take(4)?; // sequence
    }
    let count = reader.compact_size()?;
    if count == 0 {
        return None;
    }
    let start = Reader {
        bytes: reader.bytes,
    };
    for _ in 0..count {
        reader.u64()?;
        reader.var_bytes()?;
    }
    reader.take(4)?; // lock time
    if !reader.bytes.is_empty() {
        return None;
    }
    Some(Outputs {
        reader: start,
        left: count,
    })
}
