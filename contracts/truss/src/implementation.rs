use crate::design::Design;
use crate::field::Field;
use crate::site::Site;
use crate::{Ratio, TrussError};
use core::cmp::Ordering;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, Value};
use thruput_sdk::*;

/// Gas to give `submit_design`: about twice what the costliest design takes in the RV32 guest,
/// 0.44 million for [`MAX_BARS`] bars. See `tests/test_rv32.rs`.
///
/// [`MAX_BARS`]: crate::design::MAX_BARS
pub const SUBMIT_DESIGN_GAS: u64 = 1_000_000;

/// Gas to give `submit_bound`: about twice what a field on the largest grid takes in the RV32
/// guest, 43 million, nearly all of it checking its 523,776 pairs of nodes. A tenth of the
/// network's cap on a transaction's gas. See `tests/test_rv32.rs`.
pub const SUBMIT_BOUND_GAS: u64 = 90_000_000;

/// The bytes of the only item a caller stores: a commitment's block height.
pub const COMMITMENT_BYTES: u32 = 8;

/// The item fee that pays for a commitment, at the network's prices.
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(COMMITMENT_BYTES)
}

/// A share of the prize, in parts per [`WHOLE`].
pub const WHOLE: u32 = 10_000;

/// How a contest runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token the prize is in. Not the native token, which pays for storage.
    pub currency: Address<ERC20Client>,

    /// What the founder puts up, all of which the contest pays out if its best design is proved
    /// the lightest. See `settle`.
    pub prize: i128,

    /// The designer's part of what is paid out, in parts per [`WHOLE`]. The prover has the rest.
    pub design_share: u32,

    /// When the contest stops taking commitments and entries, and may be settled.
    pub closes: TimePoint,

    /// Native tokens a commitment pays for the item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A contest: its site, its terms, and who started it.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Contest {
    pub founder: ContractAddress,
    pub site: Site,
    pub terms: Terms,
}

/// The best design, or the best bound, so far.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Record {
    /// Who submitted it, and is paid for it.
    pub holder: ContractAddress,

    /// The design's volume, or the bound the field proves.
    pub value: Ratio,

    /// The height of the block its commitment was made in. Of two entries as good as each other,
    /// the one committed to first holds the record, so a copy never beats its original.
    pub committed: i64,

    /// The [`design_digest`] or [`field_digest`] of the entry, whose whole is in the calldata of
    /// the transaction that submitted it.
    pub digest: SHA256Hash,
}

/// What `settle` paid.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Settlement {
    pub designer: i128,
    pub prover: i128,
    /// What went back to the founder: the part of the prize the contest could not certify.
    pub founder: i128,
}

/// A design took the record.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct DesignRecord {
    #[topic]
    pub designer: ContractAddress,
    pub volume: Ratio,
    pub digest: SHA256Hash,
}

/// A field took the record.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct BoundRecord {
    #[topic]
    pub prover: ContractAddress,
    pub bound: Ratio,
    pub digest: SHA256Hash,
}

#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Settled {
    pub settlement: Settlement,
}

/// Tags a commitment as one to an entry in a contest of this contract.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/truss/commitment";

/// Tags a design's digest.
pub const DESIGN_DOMAIN: &[u8] = b"thruput-examples/truss/design";

/// Tags a field's digest.
pub const FIELD_DOMAIN: &[u8] = b"thruput-examples/truss/field";

/// What a contestant commits to before submitting an entry: the SHA-256 of
/// [`COMMITMENT_DOMAIN`], then the contest's address, the contestant's address, the salt, and the
/// entry's [`design_digest`] or [`field_digest`], 32 bytes each.
///
/// The commitment names the contestant, so nobody else can submit under it.
pub fn commitment(
    truss: &ContractAddress,
    contestant: &ContractAddress,
    salt: &SHA256Hash,
    digest: &SHA256Hash,
) -> SHA256Hash {
    let mut bytes = [0u8; COMMITMENT_DOMAIN.len() + 4 * 32];
    let fields: [&[u8]; 4] = [truss.as_ref(), contestant.as_ref(), &**salt, &**digest];
    bytes[..COMMITMENT_DOMAIN.len()].copy_from_slice(COMMITMENT_DOMAIN);
    for (i, field) in fields.iter().enumerate() {
        let at = COMMITMENT_DOMAIN.len() + 32 * i;
        bytes[at..at + 32].copy_from_slice(field);
    }
    sha256(&bytes)
}

/// A design's digest: the SHA-256 of [`DESIGN_DOMAIN`], then its scale (8 bytes), its number of
/// joints (4) and each joint's `x` and `y` (4 each), then its number of bars (4) and each bar's
/// `from` and `to` (4 each) and density (8). Every number big-endian.
pub fn design_digest(design: &Design) -> SHA256Hash {
    let mut digest = Digest::new(DESIGN_DOMAIN);
    digest.put(&design.scale.to_be_bytes());
    digest.put(&(design.joints.len() as u32).to_be_bytes());
    for joint in &design.joints {
        digest.put(&joint.x.to_be_bytes());
        digest.put(&joint.y.to_be_bytes());
    }
    digest.put(&(design.bars.len() as u32).to_be_bytes());
    for bar in &design.bars {
        digest.put(&bar.from.to_be_bytes());
        digest.put(&bar.to.to_be_bytes());
        digest.put(&bar.density.to_be_bytes());
    }
    digest.finish()
}

/// A field's digest: the SHA-256 of [`FIELD_DOMAIN`], then its scale (4 bytes), its number of
/// moves (4) and each move (4). Every number big-endian.
pub fn field_digest(field: &Field) -> SHA256Hash {
    let mut digest = Digest::new(FIELD_DOMAIN);
    digest.put(&field.scale.to_be_bytes());
    digest.put(&(field.moves.len() as u32).to_be_bytes());
    for m in &field.moves {
        digest.put(&m.to_be_bytes());
    }
    digest.finish()
}

/// SHA-256 through a buffer, so that hashing a large entry takes a few dozen host calls rather
/// than one for every number.
///
/// `Hasher::update` takes `&I` for a sized `I: AsRef<[u8]>`, so a byte slice goes to it as
/// `&&[u8]`.
struct Digest {
    hasher: Hasher,
    buf: [u8; 256],
    len: usize,
}

impl Digest {
    fn new(domain: &[u8]) -> Self {
        let mut hasher = Hasher::new();
        hasher.update(&domain);
        Self {
            hasher,
            buf: [0; 256],
            len: 0,
        }
    }

    // `bytes` is at most 8 long.
    fn put(&mut self, bytes: &[u8]) {
        if self.len + bytes.len() > self.buf.len() {
            self.flush();
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
    }

    fn flush(&mut self) {
        let full: &[u8] = &self.buf[..self.len];
        self.hasher.update(&full);
        self.len = 0;
    }

    fn finish(mut self) -> SHA256Hash {
        self.flush();
        self.hasher.finish()
    }
}

/// A contest for the lightest truss that carries a site's loads to its supports.
///
/// Contestants submit two kinds of entry. A [design](crate::design) is a truss, and its volume is
/// an upper bound on the least material the loads need. A [field](crate::field) is a proof of a
/// lower bound. The contract checks both exactly, and keeps the lightest design and the highest
/// bound. The bound can never pass the design; when the two meet, the design is proved the
/// lightest there is.
///
/// At the close, the prize pays out in proportion to how much of the design the bound certifies:
/// the prize times bound over volume, split between the two record holders by the terms'
/// `design_share`. The founder gets back the rest.
///
/// An entry is public once it is sent, so a contestant first commits to it, and submits it in a
/// later block.
#[thruput_sdk::storage]
pub struct Truss {
    contest: Value<Contest>,
    // The lightest design so far, and the highest bound. Each is one value, so of two records in
    // one block, one lands, and the other, if it is still a record, lands in a later one.
    design: Value<Record>,
    bound: Value<Record>,
    // The block each commitment was first made in: its height, as 8 big-endian bytes. A fixed
    // size, so that the item fee covers it.
    commitments: Map<SHA256Hash, Value<[u8; COMMITMENT_BYTES as usize]>>,
    settlement: Value<Settlement>,
}

impl Truss {
    fn load(&self) -> Contest {
        self.contest
            .try_get()
            .none_if_missing()
            .or_throw(TrussError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && terms.prize > 0
            && terms.design_share <= WHOLE
            && terms.item_fee >= 0
            && get_block_timepoint() < terms.closes
    }

    fn ensure_open(contest: &Contest) {
        ensure(
            get_block_timepoint() < contest.terms.closes,
            TrussError::Closed,
        );
    }

    // The height of the block the caller committed, with `salt`, to the entry with `digest`. It
    // must be an earlier block than this one: before anyone could have seen the entry. One made
    // earlier in this same transaction is there, so check the block.
    fn commitment_of(&self, salt: &SHA256Hash, digest: &SHA256Hash) -> i64 {
        let commitment = commitment(&get_current_address(), &get_caller(), salt, digest);
        self.committed(commitment)
            .filter(|made| *made < get_block_height().into_inner())
            .or_throw(TrussError::NotCommitted)
    }
}

// Whether an entry with `better` (its ordering against the record, `Greater` if it is better),
// committed at height `made`, takes the record `best`.
fn takes(better: Ordering, made: i64, best: &Record) -> bool {
    match better {
        Ordering::Greater => true,
        Ordering::Equal => made < best.committed,
        Ordering::Less => false,
    }
}

#[contract(
    throws(TrussError, thruput_erc20_if::ERC20Error),
    emits(DesignRecord, BoundRecord, Settled)
)]
impl Truss {
    /// Start a contest on `site`, which must pass [`Site::check`], taking the prize from the
    /// caller, the founder, on an allowance. Call it in the transaction that deploys the
    /// contract.
    ///
    /// The terms' currency is a token other than this contract and the native token, the prize is
    /// positive, the design share at most [`WHOLE`], the item fee not negative, and the close
    /// later than now. On a network that prices storage, send the contract's address the native
    /// tokens for its own items before deploying it: the contest, the two records, and the
    /// settlement.
    pub fn initialize(&mut self, site: Site, terms: Terms) {
        ensure(
            self.contest.try_get().none_if_missing().is_none(),
            TrussError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), TrussError::InvalidTerms);
        site.check().unwrap_or_else(|e| throw(e));

        let founder = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&founder, &get_current_address(), terms.prize);
        self.contest.set_exclusive(&Contest {
            founder,
            site,
            terms,
        });
    }

    /// Commit to an entry, a block or more before submitting it: see [`commitment`]. The caller
    /// pays the item fee in native tokens, on an allowance they grant this contract.
    ///
    /// A commitment keeps the block it was first made in: making it again changes nothing, and
    /// stores and costs nothing.
    pub fn commit(&mut self, commitment: SHA256Hash) {
        let contest = self.load();
        Self::ensure_open(&contest);
        if self.committed(commitment).is_some() {
            return;
        }
        let fee = contest.terms.item_fee;
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &get_caller(),
                &get_current_address(),
                fee,
            );
        }
        let height = get_block_height().into_inner();
        self.commitments
            .at_mut(&commitment)
            .set(&height.to_be_bytes());
    }

    /// Submit `design`, committed to with `salt` in an earlier block. Returns its volume.
    ///
    /// The design must carry the site's loads (see [`Design::volume`]), and take the record:
    /// be lighter than the lightest design so far, or as light and committed to first. Give it
    /// [`SUBMIT_DESIGN_GAS`].
    pub fn submit_design(&mut self, design: Design, salt: SHA256Hash) -> Ratio {
        let contest = self.load();
        Self::ensure_open(&contest);
        let digest = design_digest(&design);
        let made = self.commitment_of(&salt, &digest);

        let volume = design.volume(&contest.site).unwrap_or_else(|e| throw(e));
        if let Some(best) = self.design() {
            ensure(
                takes(best.value.cmp(&volume), made, &best),
                TrussError::NotARecord,
            );
        }

        let designer = get_caller();
        self.design.set(&Record {
            holder: designer,
            value: volume,
            committed: made,
            digest,
        });
        log_event(&DesignRecord {
            designer,
            volume,
            digest,
        });
        volume
    }

    /// Submit `field`, committed to with `salt` in an earlier block. Returns the bound it proves.
    ///
    /// The field must pass [`Field::work`] and [`Field::check`], and take the record: prove a
    /// higher bound than the best so far, or as high and be committed to first. The record is
    /// checked before the field's half a million pairs, so a field that would not take it costs
    /// little to refuse. Give it [`SUBMIT_BOUND_GAS`].
    pub fn submit_bound(&mut self, field: Field, salt: SHA256Hash) -> Ratio {
        let contest = self.load();
        Self::ensure_open(&contest);
        let digest = field_digest(&field);
        let made = self.commitment_of(&salt, &digest);

        let bound = field.work(&contest.site).unwrap_or_else(|e| throw(e));
        if let Some(best) = self.bound() {
            ensure(
                takes(bound.cmp(&best.value), made, &best),
                TrussError::NotARecord,
            );
        }
        field.check(&contest.site).unwrap_or_else(|e| throw(e));

        let prover = get_caller();
        self.bound.set(&Record {
            holder: prover,
            value: bound,
            committed: made,
            digest,
        });
        log_event(&BoundRecord {
            prover,
            bound,
            digest,
        });
        bound
    }

    /// Pay out the prize, once the contest has closed. Anyone may call it, once.
    ///
    /// The contest pays the prize times the bound over the volume: all of it if the best design is
    /// proved the lightest, and none if there is no design or no bound. The designer has
    /// `design_share` parts per [`WHOLE`] of that, and the prover the rest. The founder gets back
    /// what is left.
    pub fn settle(&mut self) -> Settlement {
        let contest = self.load();
        ensure(
            get_block_timepoint() >= contest.terms.closes,
            TrussError::NotClosed,
        );
        ensure(self.settlement().is_none(), TrussError::AlreadySettled);

        let terms = contest.terms;
        let (design, bound) = (self.design(), self.bound());
        let paid = match (&design, &bound) {
            // Weak duality keeps the bound at or below the volume, so this is at most the prize.
            // Each product is below 2^103: see `Ratio`.
            (Some(d), Some(b)) => mul_div_u128(
                terms.prize as u128,
                b.value.num * u128::from(d.value.den),
                u128::from(b.value.den) * d.value.num,
            ),
            _ => 0,
        };
        let designer = mul_div_u128(paid, terms.design_share.into(), WHOLE.into());
        let settlement = Settlement {
            designer: designer as i128,
            prover: (paid - designer) as i128,
            founder: terms.prize - paid as i128,
        };
        // Exclusive, so that of two settlements in one block, which both found none, one lands.
        self.settlement.set_exclusive(&settlement);

        let currency = terms.currency.client();
        let payees = [
            (design.map(|d| d.holder), settlement.designer),
            (bound.map(|b| b.holder), settlement.prover),
            (Some(contest.founder), settlement.founder),
        ];
        for (payee, amount) in payees {
            if let Some(payee) = payee.filter(|_| amount > 0) {
                currency.transfer(&payee, amount);
            }
        }
        log_event(&Settled { settlement });
        settlement
    }

    pub fn contest(&self) -> Contest {
        self.load()
    }

    /// The lightest design so far, if there is one.
    pub fn design(&self) -> Option<Record> {
        self.design.try_get().none_if_missing()
    }

    /// The highest bound so far, if there is one.
    pub fn bound(&self) -> Option<Record> {
        self.bound.try_get().none_if_missing()
    }

    /// Whether the lightest design so far is proved the lightest there is: the bound has met it.
    pub fn proven(&self) -> bool {
        match (self.design(), self.bound()) {
            (Some(design), Some(bound)) => design.value == bound.value,
            _ => false,
        }
    }

    /// The height of the block `commitment` was first made in, if it was.
    pub fn committed(&self, commitment: SHA256Hash) -> Option<i64> {
        self.commitments
            .at(&commitment)
            .try_get()
            .none_if_missing()
            .map(i64::from_be_bytes)
    }

    /// What the contest paid out, once it has.
    pub fn settlement(&self) -> Option<Settlement> {
        self.settlement.try_get().none_if_missing()
    }
}
