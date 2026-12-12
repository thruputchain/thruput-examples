use crate::bitcoin::{self, Header, MEDIAN_SPAN, RETARGET_INTERVAL, RawHeader};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, Value};
use thruput_sdk::*;

/// The most headers one call takes: a day of Bitcoin's blocks.
pub const MAX_BATCH: u32 = 144;

/// The most levels a Merkle branch has. A block of 4 million weight units holds at most about
/// 17,000 transactions, which is 15 levels.
pub const MAX_DEPTH: u32 = 20;

/// How many earlier block times a checkpoint brings: those the median time past of the block after
/// it needs, with the checkpoint's own.
pub const PREVIOUS_TIMES: u32 = MEDIAN_SPAN as u32 - 1;

pub type Headers = VecM<RawHeader, MAX_BATCH>;
pub type Branch = VecM<SHA256Hash, MAX_DEPTH>;
pub type PreviousTimes = VecM<u32, PREVIOUS_TIMES>;

/// Gas to give `submit` for a full batch: about twice the costliest measured in the RV32 guest, 1.6
/// million for 144 headers that replace as many of the best chain. Extending the chain by 144
/// takes 0.9 million. See `tests/test_rv32.rs`.
pub const SUBMIT_GAS: u64 = 3_200_000;

/// The most bytes an item the relay stores can hold: a block. Its merkle root takes 32 bytes and
/// its work 32; its height, time and bits take up to 5 each, since an integer is stored in as few
/// bytes as it needs. A best-chain entry takes 32, and the tip 69.
pub const MAX_ITEM_BYTES: u32 = 79;

/// The item fee that pays for the largest item the relay stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// The consensus rules the relay checks headers against.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Rules {
    /// The easiest target a block may have, in compact form: Core's `powLimit`. Mainnet's is
    /// `0x1d00ffff`.
    pub pow_limit: u32,
    /// Whether the target changes every 2016 blocks, as on mainnet. A test chain may keep it
    /// fixed, as regtest does.
    pub retarget: bool,
}

/// The block the relay starts from, which it takes on trust, and the times its checks of the next
/// blocks need from before it.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Checkpoint {
    pub header: RawHeader,
    pub height: u32,
    /// The time of the first block of the checkpoint's retarget period: the block at
    /// `height - height % 2016`.
    pub period_start: u32,
    /// The times of the blocks before the checkpoint, oldest first: ten of them, or every one if
    /// there are fewer.
    pub previous: PreviousTimes,
}

/// How a relay runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Config {
    pub rules: Rules,
    pub checkpoint: Checkpoint,
    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A block the relay has checked, under its hash.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Block {
    pub height: u32,
    pub time: u32,
    pub bits: u32,
    pub merkle_root: SHA256Hash,
    /// The work of the chain from the checkpoint through this block: the expected number of hashes
    /// it took. The checkpoint's is zero.
    pub work: U256,
}

/// The last block of the chain with the most work the relay has seen.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Tip {
    pub hash: SHA256Hash,
    pub height: u32,
    pub work: U256,
}

/// Where a transaction is: its block, and the Merkle branch from it to the block's root.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct TxProof {
    pub block: SHA256Hash,
    /// The siblings from the transaction up, as [`bitcoin::merkle_root`] takes them.
    pub branch: Branch,
    /// The transaction's position in the block. The coinbase is 0.
    pub index: u32,
}

#[contract_exception]
pub enum RelayError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The rules, the checkpoint or the item fee are not ones a relay can run on: see
    /// `initialize`.
    InvalidConfig = 3,
    EmptyBatch = 4,
    /// The first header's parent is not on the best chain.
    UnknownParent = 5,
    /// A header's parent is not the header before it.
    NotLinked = 6,
    /// A header's target is not the one the rules give its height.
    WrongTarget = 7,
    /// A header's hash is above its target.
    InsufficientWork = 8,
    /// A header's time is not later than the median of the eleven blocks before it.
    TooEarly = 9,
    /// A header's time is more than two hours ahead of the chain's clock.
    TooFarAhead = 10,
    /// The batch would not end with more work than the tip has.
    NotMoreWork = 11,
    UnknownBlock = 12,
    /// The branch does not lead from the transaction to the block's Merkle root.
    BadProof = 13,
}

/// The tip moved to `tip`, from `fork`, the height the batch built on. A fork below the old tip's
/// height is a reorganization.
#[derive(Event, Clone, Debug)]
pub struct Advanced {
    #[topic]
    pub tip: SHA256Hash,
    pub height: u32,
    pub fork: u32,
}

/// A Bitcoin light client: it follows the chain of headers with the most work from a checkpoint,
/// checking each header's proof of work, its target and its time as a full node would, and proves
/// that a transaction is in a block of that chain, and how deep.
///
/// Anyone may submit headers. A batch must build on a block of the best chain and end with more
/// work than the tip has, so the relay stores no header that is not, when it lands, on the chain
/// with the most work it has seen: making one takes as much hashing as Bitcoin's miners do.
///
/// Whoever needs a proof has a reason to submit the headers it needs. See the `ferry` crate, which
/// sells tokens for bitcoin.
#[thruput_sdk::storage]
pub struct Relay {
    config: Value<Config>,
    // Every block the relay checked, under its hash, including those of a branch a reorganization
    // left.
    blocks: Map<SHA256Hash, Value<Block>>,
    // The best chain: the block at each height, up to the tip's. Above the tip, a reorganization to
    // a shorter chain may leave entries; they are not read.
    best: Map<u32, Value<SHA256Hash>>,
    tip: Value<Tip>,
}

impl Relay {
    fn load(&self) -> Config {
        self.config
            .try_get()
            .none_if_missing()
            .or_throw(RelayError::NotInitialized)
    }

    fn valid(config: &Config) -> bool {
        let checkpoint = &config.checkpoint;
        let header = Header::parse(&checkpoint.header);
        let previous = &checkpoint.previous;
        // How far back the checkpoint's period started. If its first block is among the times the
        // checkpoint brings, or is the checkpoint, the two must agree.
        let back = (checkpoint.height % RETARGET_INTERVAL) as usize;
        let agrees = match back {
            0 => checkpoint.period_start == header.time,
            back if back <= previous.len() => {
                previous[previous.len() - back] == checkpoint.period_start
            }
            _ => true,
        };
        let limit = bitcoin::target(config.rules.pow_limit);
        let target = bitcoin::target(header.bits);
        matches!((target, limit), (Some(target), Some(limit)) if target <= limit)
            && previous.len() == checkpoint.height.min(PREVIOUS_TIMES) as usize
            && agrees
            && config.item_fee >= 0
            && config.item_fee.checked_mul(2 * MAX_BATCH as i128).is_some()
    }

    fn current_tip(&self) -> Tip {
        self.tip
            .try_get()
            .none_if_missing()
            .or_throw(RelayError::NotInitialized)
    }

    // Whether `hash`, of a block at `height`, is on the best chain that ends at `tip`.
    fn on_best_chain(&self, tip: &Tip, hash: &SHA256Hash, height: u32) -> bool {
        height <= tip.height && self.block_at(height) == Some(*hash)
    }

    // How deep `block`, with hash `hash`, is in the best chain that ends at `tip`.
    fn depth(&self, tip: &Tip, hash: &SHA256Hash, block: &Block) -> u32 {
        if self.on_best_chain(tip, hash, block.height) {
            tip.height - block.height + 1
        } else {
            0
        }
    }

    fn block_at(&self, height: u32) -> Option<SHA256Hash> {
        self.best.at(&height).try_get().none_if_missing()
    }

    fn known(&self, hash: &SHA256Hash) -> Option<Block> {
        self.blocks.at(hash).try_get().none_if_missing()
    }

    // The time of the best-chain block at `height`, at or below the block a batch builds on: from
    // the relay's blocks back to the checkpoint, then from the times the checkpoint brought.
    fn time_at(&self, config: &Config, height: u32) -> u32 {
        let checkpoint = &config.checkpoint;
        if height >= checkpoint.height {
            let hash = self
                .block_at(height)
                .expect("the best chain is stored from the checkpoint");
            return self
                .known(&hash)
                .expect("best-chain blocks are stored")
                .time;
        }
        let previous = &checkpoint.previous;
        let back = (checkpoint.height - height) as usize;
        if back <= previous.len() {
            return previous[previous.len() - back];
        }
        // Only a retarget reaches further back: to the first block of the checkpoint's period.
        checkpoint.period_start
    }

    // Take the item fee for `items` items from the caller, in native tokens, on an allowance.
    fn charge(config: &Config, items: i128) {
        // `initialize` checked that this fits, for the most items a call stores.
        let fee = config.item_fee * items;
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &get_caller(),
                &get_current_address(),
                fee,
            );
        }
    }
}

/// The times of the blocks a header's median time past is taken over, oldest first, as a batch
/// moves along.
struct Window {
    times: [u32; MEDIAN_SPAN],
    len: usize,
}

impl Window {
    fn push(&mut self, time: u32) {
        if self.len == MEDIAN_SPAN {
            self.times.copy_within(1.., 0);
            self.len -= 1;
        }
        self.times[self.len] = time;
        self.len += 1;
    }

    fn median(&self) -> u32 {
        bitcoin::median(&self.times[..self.len])
    }
}

#[contract(throws(RelayError, thruput_erc20_if::ERC20Error), emits(Advanced))]
impl Relay {
    /// Start the relay at `checkpoint`, a block it takes on trust. Call it in the transaction that
    /// deploys the contract.
    ///
    /// The rules' limit must encode a target, and the checkpoint's bits one within it; the
    /// checkpoint must bring the times its successors' checks need; and the item fee must not be
    /// negative. On a
    /// network that prices storage, send the contract's address the native tokens for its own
    /// items before deploying it: its configuration, the checkpoint's block, its best-chain entry
    /// and the tip.
    pub fn initialize(&mut self, config: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            RelayError::AlreadyInitialized,
        );
        ensure(Self::valid(&config), RelayError::InvalidConfig);
        let checkpoint = &config.checkpoint;
        let header = Header::parse(&checkpoint.header);
        let hash = bitcoin::hash256(&checkpoint.header);
        self.blocks.at_mut(&hash).set(&Block {
            height: checkpoint.height,
            time: header.time,
            bits: header.bits,
            merkle_root: header.merkle_root,
            work: U256::ZERO,
        });
        self.best.at_mut(&checkpoint.height).set(&hash);
        self.tip.set(&Tip {
            hash,
            height: checkpoint.height,
            work: U256::ZERO,
        });
        self.config.set_exclusive(&config);
    }

    pub fn config(&self) -> Config {
        self.load()
    }

    pub fn tip(&self) -> Tip {
        self.current_tip()
    }

    /// The block with hash `hash`, if the relay has checked it.
    pub fn block(&self, hash: SHA256Hash) -> Option<Block> {
        self.known(&hash)
    }

    /// The hash of the best chain's block at `height`, if the chain reaches it.
    pub fn best(&self, height: u32) -> Option<SHA256Hash> {
        (height <= self.current_tip().height)
            .then(|| self.block_at(height))
            .flatten()
    }

    /// How deep block `hash` is in the best chain: 1 for the tip, 2 for its parent, and so on.
    /// Zero if it is not on the best chain.
    pub fn confirmations(&self, hash: SHA256Hash) -> u32 {
        let tip = self.current_tip();
        self.known(&hash)
            .map_or(0, |block| self.depth(&tip, &hash, &block))
    }

    /// How deep the transaction `txid` is in the best chain, by `proof`: zero if its block is not
    /// on the best chain. Throws if the relay does not know the block, or the branch does not lead
    /// to its root.
    pub fn verify_tx(&self, txid: SHA256Hash, proof: TxProof) -> u32 {
        let tip = self.current_tip();
        let block = self.known(&proof.block).or_throw(RelayError::UnknownBlock);
        let root = bitcoin::merkle_root(&txid, &proof.branch, proof.index);
        ensure(root == Some(block.merkle_root), RelayError::BadProof);
        self.depth(&tip, &proof.block, &block)
    }

    /// Check `headers`, a chain that builds on a block of the best chain, and make its last header
    /// the tip. Returns the new tip.
    ///
    /// Each header must name the one before it, carry the target the rules give its height, hash
    /// to no more than that target, and have a time later than the median of the eleven blocks
    /// before it and at most two hours past the chain's clock. The batch must end with more work
    /// than the tip has: a branch that replaces some of the best chain comes whole, in one batch.
    ///
    /// The caller pays the item fee for two items a header: its block, and its best-chain entry.
    /// Give a full batch [`SUBMIT_GAS`].
    pub fn submit(&mut self, headers: Headers) -> Tip {
        let config = self.load();
        ensure(!headers.is_empty(), RelayError::EmptyBatch);
        let limit = bitcoin::target(config.rules.pow_limit).expect("checked at initialize");
        let now = (get_block_timepoint() - TimePoint::UNIX_EPOCH).as_secs();
        let tip = self.current_tip();

        let mut hash = Header::parse(&headers[0]).prev;
        let mut parent = self
            .known(&hash)
            .filter(|parent| self.on_best_chain(&tip, &hash, parent.height))
            .or_throw(RelayError::UnknownParent);
        let fork = parent.height;

        // The times the first header's median is over: its parent's, and up to ten before it.
        let mut window = Window {
            times: [0; MEDIAN_SPAN],
            len: 0,
        };
        let checkpoint = &config.checkpoint;
        let reach = checkpoint.height - checkpoint.previous.len() as u32;
        for height in fork.saturating_sub(PREVIOUS_TIMES).max(reach)..=fork {
            window.push(self.time_at(&config, height));
        }

        // The batch's times, which a retarget in it may need.
        let mut times = Vec::with_capacity(headers.len());
        for raw in headers.iter() {
            let header = Header::parse(raw);
            let height = parent.height + 1;
            ensure(header.prev == hash, RelayError::NotLinked);

            let expected = if config.rules.retarget && height % RETARGET_INTERVAL == 0 {
                // The period's first block is in this batch, or on the best chain below it.
                let start = height - RETARGET_INTERVAL;
                let first = match start.checked_sub(fork + 1) {
                    Some(i) => times[i as usize],
                    None => self.time_at(&config, start),
                };
                bitcoin::retarget(parent.bits, first, parent.time, limit)
            } else {
                parent.bits
            };
            ensure(header.bits == expected, RelayError::WrongTarget);
            let target = bitcoin::target(header.bits)
                .filter(|target| *target <= limit)
                .or_throw(RelayError::WrongTarget);
            hash = bitcoin::hash256(raw);
            ensure(
                bitcoin::as_number(&hash) <= target,
                RelayError::InsufficientWork,
            );
            ensure(header.time > window.median(), RelayError::TooEarly);
            ensure(
                u64::from(header.time) <= now + u64::from(bitcoin::MAX_FUTURE_SECS),
                RelayError::TooFarAhead,
            );

            window.push(header.time);
            times.push(header.time);
            parent = Block {
                height,
                time: header.time,
                bits: header.bits,
                merkle_root: header.merkle_root,
                work: parent.work + bitcoin::work(target),
            };
            // A throw later in the call discards these writes with the rest. Two relayers who
            // submit the same batch in one block write the same bytes, which merge; batches that
            // disagree about a height conflict, and one of them lands.
            self.blocks.at_mut(&hash).set(&parent);
            self.best.at_mut(&height).set(&hash);
        }
        ensure(parent.work > tip.work, RelayError::NotMoreWork);

        let tip = Tip {
            hash,
            height: parent.height,
            work: parent.work,
        };
        self.tip.set(&tip);
        Self::charge(&config, 2 * headers.len() as i128);
        log_event(&Advanced {
            tip: hash,
            height: tip.height,
            fork,
        });
        tip
    }
}
