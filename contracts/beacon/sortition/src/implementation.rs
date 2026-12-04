use crate::shuffle;
use beacon::{BeaconClient, BeaconError};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;

/// A draw's id: [`draw_id`] of its organizer and their label.
pub type DrawId = SHA256Hash;

/// The most candidates one [`SortitionClient::enroll`] takes.
pub const MAX_BATCH: u32 = 32;

/// Candidates, in the order they enroll.
pub type Candidates = VecM<ContractAddress, MAX_BATCH>;

/// The most bytes an item the contract stores holds: a draw. Its organizer takes 32 bytes, and its
/// round, close and seats up to 9, 9 and 5, since an integer is stored in as few bytes as it
/// needs. A candidate takes 32, and an index up to 5.
pub const MAX_ITEM_BYTES: u32 = 55;

/// The item fee that pays for the largest item the contract stores, at the network's prices.
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// How the contract runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The beacon every draw takes its randomness from. It is fixed here, not chosen by each
    /// organizer: a "beacon" of the organizer's own could answer whatever they liked.
    pub beacon: Address<BeaconClient>,
    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Draw {
    pub organizer: ContractAddress,
    /// The beacon round whose randomness decides the draw.
    pub round: u64,
    /// Enrollment closes when the round's reveal phase begins: before anyone can know its seed.
    pub closes: TimePoint,
    /// How many are drawn: all the candidates, if there are no more than this.
    pub seats: u32,
}

#[contract_exception]
pub enum SortitionError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The item fee is negative.
    InvalidTerms = 3,
    /// The organizer has a draw with this label already.
    AlreadyExists = 4,
    NoSuchDraw = 5,
    /// A draw seats at least one.
    NoSeats = 6,
    /// The round's reveal phase has begun: its seed may be known.
    RoundTooLate = 7,
    /// Only the organizer enrolls candidates.
    NotOrganizer = 8,
    /// Enrollment has closed.
    Closed = 9,
    /// The candidate is enrolled in this draw already.
    AlreadyEnrolled = 10,
    NotEnrolled = 11,
    /// The draw's round is not final yet.
    NotDrawn = 12,
    /// The draw has fewer seats, or fewer candidates, than that.
    NoSuchSeat = 13,
    /// The draw's round has reveals, so it will have an output: it cannot move to another.
    NotVoid = 14,
}

#[derive(Event, Clone, Debug)]
pub struct Created {
    #[topic]
    pub draw: DrawId,
    #[topic]
    pub organizer: ContractAddress,
    pub round: u64,
    pub seats: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Enrolled {
    #[topic]
    pub draw: DrawId,
    #[topic]
    pub candidate: ContractAddress,
    pub index: u32,
}

/// Nobody revealed in the draw's round, so it moved to a later one.
#[derive(Event, Clone, Debug)]
pub struct Moved {
    #[topic]
    pub draw: DrawId,
    pub round: u64,
}

/// Tags a draw's id.
pub const DRAW_DOMAIN: &[u8] = b"thruput-examples/sortition/draw";

/// Tags a draw's shuffle seed.
pub const SHUFFLE_DOMAIN: &[u8] = b"thruput-examples/sortition/shuffle";

/// A draw's id: SHA-256 of [`DRAW_DOMAIN`], the organizer's address and a label they choose.
pub fn draw_id(organizer: &ContractAddress, label: &SHA256Hash) -> DrawId {
    let mut bytes = [0u8; DRAW_DOMAIN.len() + 64];
    bytes[..DRAW_DOMAIN.len()].copy_from_slice(DRAW_DOMAIN);
    bytes[DRAW_DOMAIN.len()..][..32].copy_from_slice(organizer.as_ref());
    bytes[DRAW_DOMAIN.len() + 32..].copy_from_slice(&**label);
    sha256(&bytes)
}

/// The seed of a draw's shuffle: SHA-256 of [`SHUFFLE_DOMAIN`], the draw's id and its round's
/// randomness. Draws on one round shuffle independently.
pub fn shuffle_seed(draw: &DrawId, randomness: &SHA256Hash) -> SHA256Hash {
    let mut bytes = [0u8; SHUFFLE_DOMAIN.len() + 64];
    bytes[..SHUFFLE_DOMAIN.len()].copy_from_slice(SHUFFLE_DOMAIN);
    bytes[SHUFFLE_DOMAIN.len()..][..32].copy_from_slice(&**draw);
    bytes[SHUFFLE_DOMAIN.len() + 32..].copy_from_slice(&**randomness);
    sha256(&bytes)
}

/// Draws by lot: an organizer enrolls candidates, and a round of the beacon picks which of them
/// take a draw's seats.
///
/// The organizer chooses who may be drawn, and how many seats there are, before anyone can know
/// the result: enrollment closes when the draw's beacon round begins taking reveals. Nobody
/// chooses who is drawn. Once the round is final, its randomness keys a shuffle of the candidates
/// in the order they enrolled, and the first `seats` positions are seated.
#[thruput_sdk::storage]
pub struct Sortition {
    terms: Value<Terms>,
    draws: Map<DrawId, Value<Draw>>,
    // Each draw's candidates, by index, and each candidate's index.
    candidates: Map<DrawId, Map<u32, Value<ContractAddress>>>,
    indices: Map<DrawId, Map<ContractAddress, Value<u32>>>,
    counts: Map<DrawId, Balance>,
}

impl Sortition {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(SortitionError::NotInitialized)
    }

    fn draw_of(&self, id: &DrawId) -> Draw {
        self.draws
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(SortitionError::NoSuchDraw)
    }

    fn count_of(&self, id: &DrawId) -> u32 {
        // Enrollments are capped below 2^32: see `enroll`.
        self.counts.at(id).get() as u32
    }

    // The draw's shuffle seed and its count of candidates, once its round is final.
    fn drawn(&self, id: &DrawId) -> (Draw, SHA256Hash, u32) {
        let terms = self.load();
        let draw = self.draw_of(id);
        let randomness = terms
            .beacon
            .client()
            .output(draw.round)
            .or_throw(SortitionError::NotDrawn);
        (draw, shuffle_seed(id, &randomness), self.count_of(id))
    }

    // Take the item fee for `items` items from `payer`, in native tokens, on an allowance.
    fn charge(terms: &Terms, payer: &ContractAddress, items: i128) {
        let fee = terms
            .item_fee
            .checked_mul(items)
            .expect("checked at initialize");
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
    throws(SortitionError, BeaconError, thruput_erc20_if::ERC20Error),
    emits(Created, Enrolled, Moved)
)]
impl Sortition {
    /// Start the contract. Call it in the transaction that deploys it.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            SortitionError::AlreadyInitialized,
        );
        let fits = terms
            .item_fee
            .checked_mul(2 * i128::from(MAX_BATCH))
            .is_some();
        ensure(terms.item_fee >= 0 && fits, SortitionError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    /// Create a draw of `seats` seats, decided by the beacon's `round`, whose reveal phase must
    /// not have begun. The caller is its organizer; returns its id, [`draw_id`] of the caller and
    /// `label`. The caller pays the item fee for the draw and its count, in native tokens on an
    /// allowance.
    pub fn create(&mut self, label: SHA256Hash, round: u64, seats: u32) -> DrawId {
        let terms = self.load();
        let organizer = get_caller();
        let id = draw_id(&organizer, &label);
        ensure(
            self.draws.at(&id).try_get().none_if_missing().is_none(),
            SortitionError::AlreadyExists,
        );
        ensure(seats > 0, SortitionError::NoSeats);
        let closes = terms.beacon.client().round_times(round).reveals_from;
        ensure(get_block_timepoint() < closes, SortitionError::RoundTooLate);
        // Exclusive, so that of two creations of one draw in one block, one lands.
        self.draws.at_mut(&id).set_exclusive(&Draw {
            organizer,
            round,
            closes,
            seats,
        });
        Self::charge(&terms, &organizer, 2);
        log_event(&Created {
            draw: id,
            organizer,
            round,
            seats,
        });
        id
    }

    /// Enroll `candidates` in draw `id`, in order, before it closes. Only the organizer may. The
    /// caller pays the item fee for two items a candidate, in native tokens on an allowance.
    ///
    /// Each candidate takes the next index. Two enrollments in one draw in one block both start
    /// from the count as the block began, so they conflict, and one lands.
    pub fn enroll(&mut self, id: DrawId, candidates: Candidates) -> u32 {
        let terms = self.load();
        let draw = self.draw_of(&id);
        ensure(get_caller() == draw.organizer, SortitionError::NotOrganizer);
        ensure(get_block_timepoint() < draw.closes, SortitionError::Closed);
        let first = self.count_of(&id);
        let count = first
            .checked_add(candidates.len() as u32)
            .or_throw(SortitionError::Closed);
        let mut by_index = self.candidates.at_mut(&id);
        let mut by_candidate = self.indices.at_mut(&id);
        for (index, candidate) in (first..).zip(candidates.iter()) {
            let mut slot = by_candidate.at_mut_exclusive(candidate);
            // This sees the candidate if it enrolled in an earlier block, or earlier in this call.
            ensure(
                slot.try_get().none_if_missing().is_none(),
                SortitionError::AlreadyEnrolled,
            );
            slot.set(&index);
            by_index.at_mut_exclusive(&index).set(candidate);
            log_event(&Enrolled {
                draw: id,
                candidate: *candidate,
                index,
            });
        }
        drop((by_index, by_candidate));
        self.counts.at_mut(&id).increase(i128::from(count - first));
        Self::charge(&terms, &draw.organizer, 2 * candidates.len() as i128);
        count
    }

    /// Move draw `id` to the first beacon round that has not begun its reveals, if nobody revealed
    /// in its round: a void round has no randomness. Anyone may call it. Returns the new round.
    ///
    /// Only a void round moves. A round with reveals has an output, and whoever does the
    /// squarings first knows it: letting a draw move then would let them redraw a result they
    /// did not like.
    pub fn move_on(&mut self, id: DrawId) -> u64 {
        let terms = self.load();
        let mut draw = self.draw_of(&id);
        let beacon = terms.beacon.client();
        let sealed = beacon.round_times(draw.round).sealed_at <= get_block_timepoint();
        ensure(
            sealed && beacon.entropy(draw.round).reveals == 0,
            SortitionError::NotVoid,
        );
        let after = get_block_timepoint() + TimeSpan::new(1);
        draw.round = beacon.first_round_revealing_after(after);
        // Every move in a block computes the same round, so they write the same bytes.
        self.draws.at_mut(&id).set(&draw);
        log_event(&Moved {
            draw: id,
            round: draw.round,
        });
        draw.round
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    pub fn draw(&self, id: DrawId) -> Option<Draw> {
        self.draws.at(&id).try_get().none_if_missing()
    }

    /// How many candidates draw `id` has.
    pub fn enrolled(&self, id: DrawId) -> u32 {
        self.count_of(&id)
    }

    /// The candidate enrolled at `index` in draw `id`.
    pub fn candidate(&self, id: DrawId, index: u32) -> Option<ContractAddress> {
        self.candidates
            .at(&id)
            .at(&index)
            .try_get()
            .none_if_missing()
    }

    /// Whether `candidate` was drawn in draw `id`. Throws [`SortitionError::NotDrawn`] until the
    /// draw's round is final.
    pub fn seated(&self, id: DrawId, candidate: ContractAddress) -> bool {
        let (draw, seed, count) = self.drawn(&id);
        let index = self
            .indices
            .at(&id)
            .at(&candidate)
            .try_get()
            .none_if_missing()
            .or_throw(SortitionError::NotEnrolled);
        shuffle::shuffled(index, count, &seed) < draw.seats
    }

    /// Who holds `seat` in draw `id`, counting from 0. Throws [`SortitionError::NotDrawn`] until
    /// the draw's round is final.
    pub fn seat(&self, id: DrawId, seat: u32) -> ContractAddress {
        let (draw, seed, count) = self.drawn(&id);
        ensure(
            seat < draw.seats && seat < count,
            SortitionError::NoSuchSeat,
        );
        let index = shuffle::unshuffled(seat, count, &seed);
        self.candidates.at(&id).at(&index).get()
    }
}
