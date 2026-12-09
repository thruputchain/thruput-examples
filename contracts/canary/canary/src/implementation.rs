use crate::curve::{Curve, Point, Weakness};
use crate::ristretto;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;

/// A rung's id. For a curve, its [`Curve::id`]; for Ristretto255, [`ristretto255_rung`].
pub type RungId = SHA256Hash;

/// Gas to give `open`: about twice what opening the costliest curve takes in the RV32 guest, 22
/// million for secp256k1. Nearly all of it is the 128 Miller–Rabin rounds on its 256-bit numbers.
/// See `tests/test_rv32.rs`.
pub const OPEN_GAS: u64 = 45_000_000;

/// Gas to give `claim`: about twice what the costliest claim takes in the RV32 guest, 5.6 million
/// for a 255-bit logarithm of all ones on NIST P-256, whose nonzero `a` costs two more products a
/// doubling. A claim on the Ristretto255 rung takes 0.2 million. See `tests/test_rv32.rs`.
pub const CLAIM_GAS: u64 = 11_000_000;

/// The most bytes an item the canary stores can hold: a curve's rung. Its puzzle takes 257: a byte
/// for its kind, 192 for the curve and 64 for the point. Its bits take up to 3 and the time it
/// opened up to 9, since an integer is stored in as few bytes as it needs. A fall takes up to 73,
/// a breach 44, and a commitment 8.
pub const MAX_ITEM_BYTES: u32 = 269;

/// The item fee that pays for the largest item the canary stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// How a canary runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token bounties are paid in. Not the native token, which pays for the canary's storage.
    pub currency: Address<ERC20Client>,

    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A curve, and the point on it whose logarithm takes the rung.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct CurvePuzzle {
    pub curve: Curve,
    pub point: Point,
}

/// The Ristretto255 point whose logarithm takes the rung.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct RistrettoPuzzle {
    pub point: ristretto::Point,
}

/// What a rung asks for: a discrete logarithm nobody knows.
// A curve's puzzle is eight times the size of Ristretto255's. Boxing it would need an allocator,
// which the contract otherwise does without, to save copying 256 bytes once a call.
#[allow(clippy::large_enum_variant)]
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Puzzle {
    /// The logarithm, base the curve's `g`, of a point on a curve anyone opened.
    Curve(CurvePuzzle) = 0,
    /// The logarithm, base the standard generator, of a Ristretto255 point. Every canary has
    /// this rung from the start.
    Ristretto255(RistrettoPuzzle) = 1,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Rung {
    pub puzzle: Puzzle,
    /// The bits of the group's order. The best known classical attack takes about
    /// `2^(bits/2)` steps; Shor's algorithm, on a large enough quantum computer, far fewer.
    pub bits: u32,
    pub opened_at: TimePoint,
}

/// A rung somebody took.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Fall {
    pub solver: ContractAddress,
    pub log: U256,
    pub fell_at: TimePoint,
}

/// The largest rung taken so far.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Breach {
    pub rung: RungId,
    pub bits: u32,
    pub fell_at: TimePoint,
}

#[contract_exception]
pub enum CanaryError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a canary can run on: see `initialize`.
    InvalidTerms = 3,
    /// The curve has a rung already.
    AlreadyOpen = 4,
    NoSuchRung = 5,
    /// Somebody took the rung already.
    Fallen = 6,
    /// Nobody has taken the rung yet.
    NotFallen = 7,
    /// A bounty must be for more than nothing.
    InvalidAmount = 8,
    /// No commitment to this claim from an earlier block.
    NotCommitted = 9,
    /// The number is not the puzzle point's logarithm.
    WrongLog = 10,
    /// The curve's field is not 32 to 256 bits, or not 3 modulo 4.
    FieldShape = 11,
    /// A coefficient or coordinate is not below the field's prime.
    NotReduced = 12,
    Singular = 13,
    NotOnCurve = 14,
    /// The order is not within Hasse's bound of the field's prime plus one.
    NotTheOrder = 15,
    /// The order is the field's prime.
    Anomalous = 16,
    SmallEmbeddingDegree = 17,
    FieldNotPrime = 18,
    OrderNotPrime = 19,
    /// The order times the generator is not the identity.
    WrongOrder = 20,
}

fn weak(weakness: Weakness) -> CanaryError {
    match weakness {
        Weakness::FieldShape => CanaryError::FieldShape,
        Weakness::NotReduced => CanaryError::NotReduced,
        Weakness::Singular => CanaryError::Singular,
        Weakness::NotOnCurve => CanaryError::NotOnCurve,
        Weakness::NotTheOrder => CanaryError::NotTheOrder,
        Weakness::Anomalous => CanaryError::Anomalous,
        Weakness::SmallEmbeddingDegree => CanaryError::SmallEmbeddingDegree,
        Weakness::FieldNotPrime => CanaryError::FieldNotPrime,
        Weakness::OrderNotPrime => CanaryError::OrderNotPrime,
        Weakness::WrongOrder => CanaryError::WrongOrder,
    }
}

#[derive(Event, Clone, Debug)]
pub struct Opened {
    #[topic]
    pub rung: RungId,
    #[topic]
    pub opener: ContractAddress,
    pub bits: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Funded {
    #[topic]
    pub rung: RungId,
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// Somebody took a rung, and was paid what its bounty held.
#[derive(Event, Clone, Debug)]
pub struct Fell {
    #[topic]
    pub rung: RungId,
    #[topic]
    pub solver: ContractAddress,
    pub bits: u32,
    pub log: U256,
    pub paid: i128,
}

/// What reached a taken rung's bounty in the block it fell went to its solver.
#[derive(Event, Clone, Debug)]
pub struct Collected {
    #[topic]
    pub rung: RungId,
    #[topic]
    pub solver: ContractAddress,
    pub amount: i128,
}

/// Tags the Ristretto255 rung's id.
pub const RISTRETTO255_DOMAIN: &[u8] = b"thruput-examples/canary/ristretto255";

/// Tags the seed a puzzle point is hashed from.
pub const PUZZLE_DOMAIN: &[u8] = b"thruput-examples/canary/puzzle";

/// Tags a commitment as one to a claim on a canary of this contract.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/canary/commitment";

/// The Ristretto255 rung's id: the SHA-256 of [`RISTRETTO255_DOMAIN`].
pub fn ristretto255_rung() -> RungId {
    sha256(RISTRETTO255_DOMAIN)
}

/// The seed a rung's puzzle point is hashed from: the SHA-256 of [`PUZZLE_DOMAIN`], the canary's
/// address and the rung's id. A curve's id covers its generator, so whoever picks the generator
/// picks it before the point is known, and cannot pick one whose relation to the point they know.
pub fn puzzle_seed(canary: &ContractAddress, rung: &RungId) -> SHA256Hash {
    let mut bytes = [0u8; PUZZLE_DOMAIN.len() + 64];
    bytes[..PUZZLE_DOMAIN.len()].copy_from_slice(PUZZLE_DOMAIN);
    bytes[PUZZLE_DOMAIN.len()..][..32].copy_from_slice(canary.as_ref());
    bytes[PUZZLE_DOMAIN.len() + 32..].copy_from_slice(&**rung);
    sha256(&bytes)
}

/// What a solver commits to before claiming: the SHA-256 of [`COMMITMENT_DOMAIN`], then the
/// canary's address, the rung's id, the solver's address, the salt and the logarithm, 32 bytes
/// each, the logarithm big-endian.
///
/// The commitment names the solver, so nobody else can use it, and the salt keeps a small
/// logarithm from being found by trying them all against it.
pub fn commitment(
    canary: &ContractAddress,
    rung: &RungId,
    solver: &ContractAddress,
    salt: &SHA256Hash,
    log: U256,
) -> SHA256Hash {
    let mut bytes = [0u8; COMMITMENT_DOMAIN.len() + 5 * 32];
    let fields: [&[u8]; 5] = [
        canary.as_ref(),
        &**rung,
        solver.as_ref(),
        &**salt,
        &log.to_be_bytes(),
    ];
    bytes[..COMMITMENT_DOMAIN.len()].copy_from_slice(COMMITMENT_DOMAIN);
    for (i, field) in fields.iter().enumerate() {
        let at = COMMITMENT_DOMAIN.len() + 32 * i;
        bytes[at..at + 32].copy_from_slice(field);
    }
    sha256(&bytes)
}

/// A ladder of discrete-logarithm puzzles, each with a bounty, so that the chain can tell anyone
/// who asks how large an elliptic curve somebody has broken.
///
/// Each rung is a point whose logarithm nobody knows, on a curve of some size. Anyone may open a
/// rung on a curve of their choice: the contract checks that the curve has no known shortcut, so
/// its size is what a solver must beat, and then hashes the point onto it, so the opener cannot
/// know the answer. Every canary starts with a rung on Ristretto255, the group of Ed25519 keys.
///
/// Anyone may add to a rung's bounty. Whoever finds the logarithm takes the rung and its bounty.
/// The claim reveals the logarithm, so the solver commits to it in an earlier block first.
///
/// The canary keeps the largest rung taken. A contract asks [`CanaryClient::breached`] whether a
/// curve of a given size has fallen: an account, for one, stops trusting its Ed25519 key when it
/// has. See `canary-account`.
#[thruput_sdk::storage]
pub struct Canary {
    terms: Value<Terms>,
    rungs: Map<RungId, Value<Rung>>,
    // Each rung's bounty. Funding adds, and additions merge, so any number land in one block.
    pots: Map<RungId, Balance>,
    falls: Map<RungId, Value<Fall>>,
    strongest: Value<Breach>,
    // The block each commitment was made in: its height, as 8 big-endian bytes. A fixed size, so
    // that the item fee covers it.
    commitments: Map<SHA256Hash, Value<[u8; 8]>>,
}

impl Canary {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(CanaryError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(2).is_some()
    }

    fn rung_of(&self, id: &RungId) -> Rung {
        self.rungs
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(CanaryError::NoSuchRung)
    }

    fn fall_of(&self, id: &RungId) -> Option<Fall> {
        self.falls.at(id).try_get().none_if_missing()
    }

    // Store `rung` under `id`, if nothing is there.
    fn add_rung(&mut self, id: &RungId, rung: &Rung) {
        let mut entry = self.rungs.at_mut(id);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            CanaryError::AlreadyOpen,
        );
        // Exclusive, so that of two openings of one curve in one block, which both found no rung,
        // one lands.
        entry.set_exclusive(rung);
        log_event(&Opened {
            rung: *id,
            opener: get_caller(),
            bits: rung.bits,
        });
    }

    // Pay `solver` everything in rung `id`'s bounty.
    fn pay_out(&mut self, terms: &Terms, id: &RungId, solver: &ContractAddress) -> i128 {
        let mut pot = self.pots.at_mut(id);
        let amount = pot.get();
        if amount > 0 {
            pot.decrease(amount);
            terms.currency.client().transfer(solver, amount);
        }
        amount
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
    throws(CanaryError, thruput_erc20_if::ERC20Error),
    emits(Opened, Funded, Fell, Collected)
)]
impl Canary {
    /// Start the canary, with its Ristretto255 rung. Call it in the transaction that deploys the
    /// contract.
    ///
    /// The currency is a token other than this contract and the native token, which pays for the
    /// canary's storage, and the item fee is not negative. On a network that prices storage, send
    /// the contract's address the native tokens for its own items before deploying it: its terms,
    /// the Ristretto255 rung, and that rung's pot, which the first bounty on it creates. Every
    /// other rung's opener pays for its pot.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            CanaryError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), CanaryError::InvalidTerms);
        self.terms.set_exclusive(&terms);

        let id = ristretto255_rung();
        let point = ristretto::hash_to_point(&puzzle_seed(&get_current_address(), &id))
            .expect("256 hashes hold a point");
        self.add_rung(
            &id,
            &Rung {
                puzzle: Puzzle::Ristretto255(RistrettoPuzzle { point }),
                bits: ristretto::ORDER.bit_len(),
                opened_at: get_block_timepoint(),
            },
        );
    }

    /// Open a rung on `curve`, which must pass [`Curve::check`]. Returns its id.
    ///
    /// The caller pays the item fee for the rung and its bounty, in native tokens on an allowance.
    /// Give it [`OPEN_GAS`].
    pub fn open(&mut self, curve: Curve) -> RungId {
        let terms = self.load();
        let id = curve.id();
        ensure(
            self.rungs.at(&id).try_get().none_if_missing().is_none(),
            CanaryError::AlreadyOpen,
        );
        curve
            .check()
            .unwrap_or_else(|weakness| throw(weak(weakness)));
        let point = curve
            .hash_to_point(&puzzle_seed(&get_current_address(), &id))
            .expect("256 hashes hold a point");
        self.add_rung(
            &id,
            &Rung {
                puzzle: Puzzle::Curve(CurvePuzzle { curve, point }),
                bits: curve.bits(),
                opened_at: get_block_timepoint(),
            },
        );
        Self::charge(&terms, &get_caller(), 2);
        id
    }

    /// Add `amount` of the currency, on an allowance, to rung `id`'s bounty. Nobody takes a
    /// bounty back: it is there until somebody takes the rung.
    pub fn fund(&mut self, id: RungId, amount: i128) {
        let terms = self.load();
        self.rung_of(&id);
        ensure(self.fall_of(&id).is_none(), CanaryError::Fallen);
        ensure(amount > 0, CanaryError::InvalidAmount);
        let funder = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&funder, &get_current_address(), amount);
        self.pots.at_mut(&id).lazy_increase(amount);
        log_event(&Funded {
            rung: id,
            funder,
            amount,
        });
    }

    /// Commit to a claim, a block or more before making it: see [`commitment`]. The caller pays
    /// the item fee in native tokens, on an allowance they grant this contract.
    pub fn commit(&mut self, commitment: SHA256Hash) {
        let terms = self.load();
        Self::charge(&terms, &get_caller(), 1);
        // A commitment made again moves to the later block. That never stops a claim: any claim
        // that sees the new block's commitment is in a later block still.
        let height = get_block_height().blocks_since(BlockHeight::ZERO);
        self.commitments
            .at_mut(&commitment)
            .set(&height.to_be_bytes());
    }

    /// Take rung `id` with `log`, the logarithm of its puzzle point, which the caller committed
    /// to in an earlier block with `salt`. Pays the caller the rung's bounty, and returns the
    /// amount.
    ///
    /// The caller pays the item fee for the fall and the breach it may record, in native tokens on
    /// an allowance. Give it [`CLAIM_GAS`].
    pub fn claim(&mut self, id: RungId, log: U256, salt: SHA256Hash) -> i128 {
        let terms = self.load();
        let solver = get_caller();
        let digest = commitment(&get_current_address(), &id, &solver, &salt, log);
        // The commitment must come from an earlier block: before anyone could have seen the
        // logarithm. One made earlier in this same transaction is there, so check the block.
        ensure(
            self.committed(digest)
                .is_some_and(|made| made < get_block_height().blocks_since(BlockHeight::ZERO)),
            CanaryError::NotCommitted,
        );

        let rung = self.rung_of(&id);
        ensure(self.fall_of(&id).is_none(), CanaryError::Fallen);
        let solved = match &rung.puzzle {
            Puzzle::Curve(puzzle) => puzzle.curve.is_log(log, &puzzle.point),
            Puzzle::Ristretto255(puzzle) => ristretto::is_log(log, &puzzle.point),
        };
        ensure(solved, CanaryError::WrongLog);

        let now = get_block_timepoint();
        // Exclusive, so that of two claims on this rung in one block, which both found it
        // standing, one lands.
        self.falls.at_mut(&id).set_exclusive(&Fall {
            solver,
            log,
            fell_at: now,
        });
        if self
            .strongest()
            .is_none_or(|breach| rung.bits > breach.bits)
        {
            self.strongest.set(&Breach {
                rung: id,
                bits: rung.bits,
                fell_at: now,
            });
        }
        Self::charge(&terms, &solver, 2);

        let paid = self.pay_out(&terms, &id, &solver);
        log_event(&Fell {
            rung: id,
            solver,
            bits: rung.bits,
            log,
            paid,
        });
        paid
    }

    /// Pay a taken rung's solver whatever reached its bounty in the block it fell, after the
    /// claim had read it. Anyone may call it, since it only ever pays the solver. Returns the
    /// amount.
    pub fn collect(&mut self, id: RungId) -> i128 {
        let terms = self.load();
        let fall = self.fall_of(&id).or_throw(CanaryError::NotFallen);
        let amount = self.pay_out(&terms, &id, &fall.solver);
        if amount > 0 {
            log_event(&Collected {
                rung: id,
                solver: fall.solver,
                amount,
            });
        }
        amount
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    pub fn rung(&self, id: RungId) -> Option<Rung> {
        self.rungs.at(&id).try_get().none_if_missing()
    }

    /// What rung `id`'s bounty holds, as of this block's start.
    pub fn pot(&self, id: RungId) -> i128 {
        self.pots.at(&id).get()
    }

    pub fn fall(&self, id: RungId) -> Option<Fall> {
        self.fall_of(&id)
    }

    /// The largest rung taken so far, if any.
    pub fn strongest(&self) -> Option<Breach> {
        self.strongest.try_get().none_if_missing()
    }

    /// Whether a rung of at least `bits` bits has fallen.
    pub fn breached(&self, bits: u32) -> bool {
        self.strongest().is_some_and(|breach| breach.bits >= bits)
    }

    /// The height of the block `commitment` was made in, if it was.
    pub fn committed(&self, commitment: SHA256Hash) -> Option<i64> {
        self.commitments
            .at(&commitment)
            .try_get()
            .none_if_missing()
            .map(i64::from_be_bytes)
    }
}
