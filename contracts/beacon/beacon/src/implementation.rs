use crate::vdf::{self, BYTES, Residue};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Balance, Deletable, Map, Node, Value};
use thruput_sdk::*;

/// Gas to give [`BeaconClient::finalize`]: about twice what verifying a proof takes in the RV32
/// guest. See `tests/test_rv32.rs`.
pub const FINALIZE_GAS: u64 = 90_000_000;

/// The most bytes an item a caller pays for holds: a round's output, 32 bytes. A commitment
/// holds 1, and a round's pool five integers, which the fee's base pays for.
pub const MAX_ITEM_BYTES: u32 = 32;

/// Items a reveal stores when it is a round's first: the count of reveals and four sums.
pub const POOL_ITEMS: i128 = 5;

/// The item fee that pays for the largest item the beacon stores, at the network's prices.
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// When a beacon's rounds take commitments and reveals, and the delay that seals them. Fixed when
/// the beacon starts.
///
/// Round `r` opens at `origin + r·period`. It takes commitments until `commit_span` after that,
/// then reveals for `reveal_span`, and then it is sealed: its seed is fixed, and anyone may
/// finalize it with the output of `delay` squarings. Rounds may overlap.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Schedule {
    pub origin: TimePoint,
    pub period: TimeSpan,
    pub commit_span: TimeSpan,
    /// Keep it shorter than the fastest anyone could do `delay` squarings in: a contributor who
    /// withholds a reveal must not know what difference it makes.
    pub reveal_span: TimeSpan,
    /// `T`: the squarings, one after another, between a seed and its output.
    pub delay: u64,
}

/// How a beacon runs.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    pub schedule: Schedule,
    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// When a round's phases begin. Each phase runs until the next begins.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct RoundTimes {
    /// Commitments are taken from when the beacon starts until `reveals_from`. Committing before
    /// `opens` is allowed; `opens` only says where the round sits in the schedule.
    pub opens: TimePoint,
    pub reveals_from: TimePoint,
    /// From here the seed is fixed and the round can be finalized.
    pub sealed_at: TimePoint,
}

/// A round's seed so far: how many reveals it has had, and the sums of their secrets, read as
/// four 64-bit numbers each.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Entropy {
    pub reveals: i128,
    pub sums: [i128; 4],
}

/// `y = x^(2^T) mod RSA-2048` for a round's challenge `x`, and Wesolowski's proof `π` of it,
/// 256 big-endian bytes each. See [`vdf`].
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Evaluation {
    pub y: [u8; BYTES],
    pub pi: [u8; BYTES],
}

#[contract_exception]
pub enum BeaconError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The schedule has a zero span or delay, or the item fee is negative.
    InvalidTerms = 3,
    /// The round starts too far in the future to name a time for.
    NoSuchRound = 4,
    /// The round no longer takes commitments.
    CommitClosed = 5,
    /// The round does not take reveals now.
    NotRevealing = 6,
    /// No commitment from the caller to this secret in this round, or it was revealed already.
    NotCommitted = 7,
    /// The round is not sealed yet.
    NotSealed = 8,
    /// Nobody revealed in the round. It has no output: its seed was known to everyone from the
    /// start.
    Void = 9,
    /// The evaluation is not the round's output, or its proof does not show that it is.
    InvalidEvaluation = 10,
    /// The round has no output yet.
    NotFinal = 11,
}

#[derive(Event, Clone, Debug)]
pub struct Committed {
    #[topic]
    pub round: u64,
    #[topic]
    pub contributor: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub round: u64,
    #[topic]
    pub contributor: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Finalized {
    #[topic]
    pub round: u64,
    #[topic]
    pub prover: ContractAddress,
    pub output: SHA256Hash,
}

/// Tags a commitment.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/beacon/commitment";

/// Tags a round's seed.
pub const SEED_DOMAIN: &[u8] = b"thruput-examples/beacon/seed";

/// What a contributor commits to: SHA-256 of [`COMMITMENT_DOMAIN`], then the beacon's address,
/// the round as 8 big-endian bytes, the contributor's address and the secret.
///
/// The commitment names its contributor, so only they can reveal it. The secret must be 32
/// random bytes, kept until the reveal: anyone who learns it early knows that much of the seed.
pub fn commitment(
    beacon: &ContractAddress,
    round: u64,
    contributor: &ContractAddress,
    secret: &SHA256Hash,
) -> SHA256Hash {
    vdf::sha256(&[
        COMMITMENT_DOMAIN,
        beacon.as_ref(),
        &round.to_be_bytes(),
        contributor.as_ref(),
        &**secret,
    ])
}

/// A sealed round's seed: SHA-256 of [`SEED_DOMAIN`], the beacon's address, the round, and its
/// entropy, all big-endian, the round in 8 bytes and the rest in 16.
pub fn seed(beacon: &ContractAddress, round: u64, entropy: &Entropy) -> SHA256Hash {
    let [a, b, c, d] = entropy.sums.map(i128::to_be_bytes);
    vdf::sha256(&[
        SEED_DOMAIN,
        beacon.as_ref(),
        &round.to_be_bytes(),
        &entropy.reveals.to_be_bytes(),
        &a,
        &b,
        &c,
        &d,
    ])
}

// A secret's four parts, which reveals add: 64 bits each, so it takes 2^63 reveals to overflow a
// sum.
fn parts(secret: &SHA256Hash) -> [i128; 4] {
    core::array::from_fn(|i| {
        let bytes: [u8; 8] = secret[8 * i..8 * (i + 1)].try_into().expect("8 bytes");
        i128::from(u64::from_be_bytes(bytes))
    })
}

// A round's sums. Reveals add to them, and additions merge, so any number of reveals land in one
// block.
#[thruput_sdk::storage]
pub struct Pool {
    reveals: Balance,
    sums: Array<Balance, 4>,
}

/// Randomness nobody can bias or predict: rounds of commit-reveal contributions, sealed by a
/// verifiable delay function that the contract checks.
///
/// Anyone may contribute to a round. They commit to a secret, and reveal it in the round's reveal
/// phase, and the round's seed is a hash of what was revealed. The last to reveal could still
/// choose between revealing and not, if they knew which seed was better for them. The delay
/// stops them knowing: the output is `delay` squarings modulo RSA-2048 from the seed, and nobody
/// can do those before the reveal phase ends. Anyone who has done them may finalize the round,
/// with Wesolowski's proof, which the contract checks in two 128-bit exponentiations.
///
/// A contract that wants randomness chooses a round whose reveal phase has not begun, and reads
/// [`BeaconClient::randomness`] once the round is final. See `sortition`.
#[thruput_sdk::storage]
pub struct Beacon {
    terms: Value<Terms>,
    // Commitments not yet revealed, under the round they were made for. A digest names its round
    // too, but the contract cannot read that from a hash: keying by round is what keeps a
    // commitment made after round r's deadline, under a later round, out of round r.
    commitments: Map<u64, Map<SHA256Hash, Value<bool>>>,
    pools: Map<u64, Node<Pool>>,
    outputs: Map<u64, Value<SHA256Hash>>,
}

impl Beacon {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(BeaconError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let schedule = &terms.schedule;
        *schedule.period > 0
            && *schedule.commit_span > 0
            && *schedule.reveal_span > 0
            && schedule.delay > 0
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(POOL_ITEMS).is_some()
    }

    fn times(schedule: &Schedule, round: u64) -> RoundTimes {
        let times = (|| {
            let opens = schedule
                .origin
                .checked_add(schedule.period.checked_mul(round)?)?;
            let reveals_from = opens.checked_add(schedule.commit_span)?;
            let sealed_at = reveals_from.checked_add(schedule.reveal_span)?;
            Some(RoundTimes {
                opens,
                reveals_from,
                sealed_at,
            })
        })();
        times.or_throw(BeaconError::NoSuchRound)
    }

    fn entropy_of(&self, round: u64) -> Entropy {
        let pool = self.pools.at(&round);
        Entropy {
            reveals: pool.reveals.get(),
            sums: core::array::from_fn(|i| pool.sums.at(i as u32).get()),
        }
    }

    // Take the item fee for `items` items from `payer`, in native tokens, on an allowance.
    fn charge(terms: &Terms, payer: &ContractAddress, items: i128) {
        // `initialize` checked that this fits, for the most items a call stores.
        let fee = terms.item_fee * items;
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                payer,
                &get_current_address(),
                fee,
            );
        }
    }
}

#[contract(
    throws(BeaconError, thruput_erc20_if::ERC20Error),
    emits(Committed, Revealed, Finalized)
)]
impl Beacon {
    /// Start the beacon. Call it in the transaction that deploys the contract.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            BeaconError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), BeaconError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    /// Commit to a secret for `round`, before its reveal phase: see [`commitment`]. The caller
    /// pays the item fee, in native tokens on an allowance.
    pub fn commit(&mut self, round: u64, commitment: SHA256Hash) {
        let terms = self.load();
        let times = Self::times(&terms.schedule, round);
        ensure(
            get_block_timepoint() < times.reveals_from,
            BeaconError::CommitClosed,
        );
        let contributor = get_caller();
        Self::charge(&terms, &contributor, 1);
        self.commitments
            .at_mut(&round)
            .at_mut(&commitment)
            .set(&true);
        log_event(&Committed { round, contributor });
    }

    /// Reveal the secret the caller committed to for `round`, in its reveal phase. The first
    /// reveal of a round pays the item fee for its pool, in native tokens on an allowance.
    pub fn reveal(&mut self, round: u64, secret: SHA256Hash) {
        let terms = self.load();
        let times = Self::times(&terms.schedule, round);
        let now = get_block_timepoint();
        ensure(
            times.reveals_from <= now && now < times.sealed_at,
            BeaconError::NotRevealing,
        );
        let contributor = get_caller();
        let digest = commitment(&get_current_address(), round, &contributor, &secret);
        let mut round_commitments = self.commitments.at_mut(&round);
        let mut slot = round_commitments.at_mut(&digest);
        ensure(
            slot.try_get().none_if_missing().is_some(),
            BeaconError::NotCommitted,
        );
        // Exclusive, so that of two reveals of one commitment in one block, one lands.
        slot.delete_exclusive();

        let mut pool = self.pools.at_mut(&round);
        // Every reveal in a round's first block sees no reveals yet, so each pays: that pays for
        // the pool at least once.
        if pool.reveals.get() == 0 {
            Self::charge(&terms, &contributor, POOL_ITEMS);
        }
        pool.reveals.lazy_increase(1);
        for (i, part) in parts(&secret).into_iter().enumerate() {
            pool.sums.at_mut(i as u32).lazy_increase(part);
        }
        log_event(&Revealed { round, contributor });
    }

    /// Finalize a sealed `round` with its output and proof, and return the round's randomness.
    /// The caller pays the item fee for the output, in native tokens on an allowance. Give it
    /// [`FINALIZE_GAS`].
    ///
    /// The output is a function of the round, so two finalizations of one round write the same
    /// bytes, and both land, in one block or in two. A round that is final already returns its
    /// randomness without a check.
    pub fn finalize(&mut self, round: u64, evaluation: Evaluation) -> SHA256Hash {
        if let Some(output) = self.output(round) {
            return output;
        }
        let terms = self.load();
        let times = Self::times(&terms.schedule, round);
        ensure(
            times.sealed_at <= get_block_timepoint(),
            BeaconError::NotSealed,
        );
        let entropy = self.entropy_of(round);
        ensure(entropy.reveals > 0, BeaconError::Void);

        let x = vdf::challenge(&seed(&get_current_address(), round, &entropy));
        let y: Residue = vdf::from_bytes(&evaluation.y);
        let pi: Residue = vdf::from_bytes(&evaluation.pi);
        ensure(
            vdf::verify(&x, terms.schedule.delay, &y, &pi),
            BeaconError::InvalidEvaluation,
        );

        let output = vdf::output(&y);
        let prover = get_caller();
        Self::charge(&terms, &prover, 1);
        self.outputs.at_mut(&round).set(&output);
        log_event(&Finalized {
            round,
            prover,
            output,
        });
        output
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// When `round`'s phases begin.
    pub fn round_times(&self, round: u64) -> RoundTimes {
        Self::times(&self.load().schedule, round)
    }

    /// The first round whose reveal phase begins at `time` or later: the earliest a contract can
    /// use for randomness that must be unknown at `time`.
    pub fn first_round_revealing_after(&self, time: TimePoint) -> u64 {
        let schedule = self.load().schedule;
        // Round r reveals from origin + r·period + commit_span: r ≥ (time - origin - commit_span)
        // / period, rounded up.
        let start = schedule
            .origin
            .checked_add(schedule.commit_span)
            .or_throw(BeaconError::NoSuchRound);
        if time <= start {
            return 0;
        }
        let since = *time.duration_since(&start);
        since.div_ceil(*schedule.period)
    }

    /// A round's entropy so far, as of this block's start.
    pub fn entropy(&self, round: u64) -> Entropy {
        self.entropy_of(round)
    }

    /// A sealed round's seed, or `None` if it is not sealed yet. A prover evaluates the delay
    /// function from it: see [`vdf::prove`].
    pub fn seed(&self, round: u64) -> Option<SHA256Hash> {
        let terms = self.load();
        let sealed = Self::times(&terms.schedule, round).sealed_at <= get_block_timepoint();
        sealed.then(|| seed(&get_current_address(), round, &self.entropy_of(round)))
    }

    /// Whether `commitment` waits to be revealed in `round`.
    pub fn is_committed(&self, round: u64, commitment: SHA256Hash) -> bool {
        self.commitments
            .at(&round)
            .at(&commitment)
            .try_get()
            .none_if_missing()
            .is_some()
    }

    /// The round's randomness, if it is final.
    pub fn output(&self, round: u64) -> Option<SHA256Hash> {
        self.outputs.at(&round).try_get().none_if_missing()
    }

    /// The round's randomness. Throws [`BeaconError::NotFinal`] until somebody finalizes it.
    pub fn randomness(&self, round: u64) -> SHA256Hash {
        self.output(round).or_throw(BeaconError::NotFinal)
    }
}
