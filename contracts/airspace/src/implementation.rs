use crate::sky::{Fault, MAX_HELD, MAX_MOVES, Plan, Sky, Spot};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{CapacityConstraint, Deletable, Map, NNInt, Node, Value};
use thruput_sdk::time::period_at;
use thruput_sdk::*;

/// A flight's id: see [`flight_id`].
pub type FlightId = SHA256Hash;

/// The most flights that may hold one cell in one slot.
pub const MAX_CAPACITY: u32 = 16;

/// The furthest ahead, in slots, a flight may be booked. A room is reused every `horizon + 1`
/// slots, so this also bounds the rooms a sky can have: `horizon + 1` for each cell.
pub const MAX_HORIZON: u64 = 1_023;

/// Gas to give `book`: about twice what the costliest booking takes in the RV32 guest, 10.2
/// million for a plan of [`MAX_MOVES`] moves that changes cell in every slot, through rooms in
/// use, with storage priced. Nearly all of it is reading stored rooms: one read each for a room
/// that is new or being reset, two for one in use. See `tests/test_rv32.rs`.
pub const BOOK_GAS: u64 = 20_000_000;

/// The most bytes an item the airspace stores can hold: a flight of [`MAX_MOVES`] moves, from the
/// furthest cell and slot. Its operator takes 32, its start and departure up to 13, and each move
/// a byte, since an integer is stored in as few bytes as it needs. A room's slot and its free
/// units are integers: items with no bytes.
pub const MAX_ITEM_BYTES: u32 = 112;

/// The item fee that pays for the largest item the airspace stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// The most item fees one booking pays: one for each item it stores, a room's slot and its free
/// units for each spot, and the flight, and one more, the bounty for clearing the flight.
const MAX_FEES: i128 = 2 * MAX_HELD as i128 + 2;

/// How a sky runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    pub sky: Sky,

    /// How many flights may hold one cell in one slot, from 1 to [`MAX_CAPACITY`]. At 1, any two
    /// flights stay a cell apart (see [`Sky::held`]). Above 1, a cell is large enough for that
    /// many drones to keep apart inside it by themselves.
    pub capacity: u32,

    /// When slot 0 begins. At or before the sky starts.
    pub origin: TimePoint,

    /// How long a slot lasts. A flight crosses a cell in a slot, so this and the cells' size set
    /// how fast drones fly.
    pub slot: TimeSpan,

    /// How many slots ahead, at least, a flight departs: at least 1, so that no booking holds the
    /// slot it lands in.
    pub lead: u64,

    /// How many slots ahead, at most, a flight arrives: from `lead` to [`MAX_HORIZON`].
    pub horizon: u64,

    /// The token flights pay for the spots they hold.
    pub currency: Address<ERC20Client>,

    /// What a flight pays for each spot it holds, in the currency. It does not get it back.
    pub price: i128,

    /// Who the price is paid to: whoever keeps the sky.
    pub treasury: ContractAddress,

    /// Native tokens a call pays for each item it stores, and does not get back. A booking pays
    /// one more, a bounty for whoever clears the flight's record once it has landed. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

/// A booked flight.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Flight {
    /// Who booked it: they alone may cancel it.
    pub operator: ContractAddress,
    pub plan: Plan,
}

/// What booking a plan would take, as of this block's start.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Quote {
    /// The spots the plan holds.
    pub held: u32,
    /// What it pays for them, in the currency.
    pub price: i128,
    /// What it pays for the items it stores, and the bounty for clearing its record, in native
    /// tokens.
    pub fee: i128,
    /// Whether every spot has room. Bookings in this block may still take it first.
    pub fits: bool,
}

#[contract_exception]
pub enum AirspaceError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a sky can run on: see [`Terms`].
    InvalidTerms = 3,
    /// The plan leaves the sky.
    OffTheMap = 4,
    /// The plan enters a restricted zone.
    Restricted = 5,
    /// The plan departs before the lead time.
    TooSoon = 6,
    /// The plan arrives after the horizon.
    TooFar = 7,
    /// A spot the plan holds has no room left.
    Full = 8,
    /// The operator has booked this plan already.
    AlreadyBooked = 9,
    NoSuchFlight = 10,
    /// Only the flight's operator may cancel it.
    NotOperator = 11,
    /// The flight has departed: its spots are no longer the operator's to give back.
    Departed = 12,
    /// The flight has not landed yet.
    NotLanded = 13,
}

fn fault(why: Fault) -> AirspaceError {
    match why {
        Fault::OffTheMap => AirspaceError::OffTheMap,
        Fault::Restricted => AirspaceError::Restricted,
    }
}

#[derive(Event, Clone, Debug)]
pub struct Booked {
    #[topic]
    pub flight: FlightId,
    #[topic]
    pub operator: ContractAddress,
    pub plan: Plan,
    pub held: u32,
    pub paid: i128,
}

/// A flight was cancelled before it departed. Its spots have room again from the next block.
#[derive(Event, Clone, Debug)]
pub struct Cancelled {
    #[topic]
    pub flight: FlightId,
    #[topic]
    pub operator: ContractAddress,
}

/// A landed flight's record was deleted, and whoever deleted it took the bounty its booking left.
#[derive(Event, Clone, Debug)]
pub struct Cleared {
    #[topic]
    pub flight: FlightId,
    #[topic]
    pub clearer: ContractAddress,
    pub paid: i128,
}

/// Tags a flight's id as one booked in a sky of this contract.
pub const FLIGHT_DOMAIN: &[u8] = b"thruput-examples/airspace/flight";

/// A flight's id: the SHA-256 of [`FLIGHT_DOMAIN`], the sky's address, the operator's, the
/// departure slot (8 bytes) and the start cell's `x`, `y` and `z` (4 bytes each), all big-endian,
/// then a byte for each move: its [`crate::sky::Move::code`].
///
/// An operator who books one plan twice books one flight.
pub fn flight_id(airspace: &ContractAddress, operator: &ContractAddress, plan: &Plan) -> FlightId {
    const FIXED: usize = FLIGHT_DOMAIN.len() + 32 + 32 + 8 + 3 * 4;
    let mut bytes = [0u8; FIXED + MAX_MOVES as usize];
    let mut at = 0;
    for field in [
        FLIGHT_DOMAIN,
        airspace.as_ref(),
        operator.as_ref(),
        &plan.depart.to_be_bytes(),
        &plan.start.x.to_be_bytes(),
        &plan.start.y.to_be_bytes(),
        &plan.start.z.to_be_bytes(),
    ] {
        bytes[at..at + field.len()].copy_from_slice(field);
        at += field.len();
    }
    for step in plan.moves.iter() {
        bytes[at] = step.code();
        at += 1;
    }
    sha256(&bytes[..at])
}

/// One cell's room in one slot of the ring: which slot it is for, and how many more flights may
/// hold it.
#[derive(Storage)]
struct Room {
    // The slot the room is for now. A room serves slot `s`, then `s + ring`, and so on: once a
    // slot has passed, nobody can book it, and its room is free for the next. An integer: an item
    // with no bytes to pay for.
    slot: NNInt,
    free: CapacityConstraint,
}

/// A sky that drones book flights through, a cell for a slot at a time.
///
/// The sky is a grid of cells, in layers, and time is a run of equal slots. A flight plan starts
/// in a cell, and makes a move each slot: it holds or crosses into a neighbour. In each slot, the
/// flight holds the cell it is in and the cell it is flying to. Each cell has room for a number of
/// flights in each slot, and a booking takes a unit of room from every spot (cell and slot) it
/// holds, or lands nowhere.
///
/// Each spot's room is a `CapacityConstraint`, which the runtime keeps at or above zero across a
/// whole block. A booking reads nothing that another booking writes: it only takes from rooms. So
/// flights in different parts of the sky, or the same cells at different times, all land in one
/// block, and when more flights race for a spot than it has room for, the runtime admits as many
/// as fit and turns the rest away whole.
///
/// The rooms form a ring: each cell has `horizon + 1` of them, and a slot uses the one at its
/// number modulo that. A booking that finds a room still set for an earlier slot resets it first.
/// Every booking in the block that finds it so writes the same two values, and identical writes
/// merge. So the sky never stores more than its cells times `horizon + 1` rooms, however long it
/// runs.
#[thruput_sdk::storage]
pub struct Airspace {
    terms: Value<Terms>,
    rooms: Map<u32, Node<Room>>,
    flights: Map<FlightId, Value<Flight>>,
}

impl Airspace {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(AirspaceError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        terms.sky.check()
            && (1..=MAX_CAPACITY).contains(&terms.capacity)
            && terms.origin <= get_block_timepoint()
            && *terms.slot > 0
            && terms.lead >= 1
            && (terms.lead..=MAX_HORIZON).contains(&terms.horizon)
            && currency != ContractAddress::default()
            && currency != get_current_address()
            && terms.treasury != ContractAddress::default()
            && terms.price >= 0
            && terms.price.checked_mul(MAX_HELD as i128).is_some()
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(MAX_FEES).is_some()
    }

    // The slot this block is in. `initialize` checked that the origin is not after it.
    fn current_slot(terms: &Terms) -> u64 {
        period_at(terms.origin, terms.slot, get_block_timepoint())
            .expect("the sky starts at or after its origin")
            .index
    }

    // Where `spot`'s room is: its cell's ring, at its slot's place in the ring. Below
    // 64 · 64 · 8 · 1,024 = 2²⁵.
    fn room_key(terms: &Terms, spot: &Spot) -> u32 {
        let ring = terms.horizon + 1;
        terms.sky.index(spot.cell) * ring as u32 + (spot.slot % ring) as u32
    }

    // Check `plan` against the clock and the sky, and return the spots it holds.
    fn spots_of(terms: &Terms, plan: &Plan) -> Vec<Spot> {
        let now = Self::current_slot(terms);
        ensure(
            plan.depart >= now.saturating_add(terms.lead),
            AirspaceError::TooSoon,
        );
        ensure(
            plan.arrival() <= now.saturating_add(terms.horizon),
            AirspaceError::TooFar,
        );
        terms.sky.held(plan).unwrap_or_else(|why| throw(fault(why)))
    }

    // The room `spot` has left as of this block's start, and whether its room has never been
    // stored.
    fn free_at(&self, terms: &Terms, spot: &Spot) -> (u32, bool) {
        let room = self.rooms.at(&Self::room_key(terms, spot));
        match room.slot.try_get().none_if_missing() {
            Some(slot) if slot == i128::from(spot.slot) => {
                (room.free.get_remaining_capacity() as u32, false)
            }
            set_for => (terms.capacity, set_for.is_none()),
        }
    }

    // Take a unit of `spot`'s room. Returns how many items that stored.
    fn take(&mut self, terms: &Terms, spot: &Spot) -> i128 {
        let mut room = self.rooms.at_mut(&Self::room_key(terms, spot));
        let mut stored = 0;
        match room.slot.try_get().none_if_missing() {
            Some(slot) if slot == i128::from(spot.slot) => {
                // In use: refuse it here if it was full as the block began. Whether the block's
                // other bookings leave it room is the runtime's to check, at commit. A read of
                // stored state costs far more gas than a write, so only a room in use pays for it.
                ensure(room.free.get_remaining_capacity() > 0, AirspaceError::Full);
            }
            set_for => {
                // The room is new, or still set for a slot that has passed: `book`'s window keeps
                // any two slots it can write less than a ring apart. Every booking in this block
                // that finds it so writes these same two values, and identical writes merge. It
                // has room for `capacity`, at least 1.
                if set_for.is_none() {
                    stored = 2;
                }
                room.slot.set(spot.slot.into());
                room.free.set_capacity(terms.capacity.into());
            }
        }
        room.free.consume_capacity(1);
        stored
    }

    fn flight_of(&self, id: &FlightId) -> Flight {
        self.flights
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(AirspaceError::NoSuchFlight)
    }

    // What a booking that stores `stored` items pays in native tokens: their fees, and the bounty
    // for clearing the flight. `initialize` checked that this fits.
    fn fees(terms: &Terms, stored: i128) -> i128 {
        terms.item_fee * (stored + 1)
    }

    // Take `amount` native tokens from `payer`, on an allowance.
    fn charge(payer: &ContractAddress, amount: i128) {
        if amount > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                payer,
                &get_current_address(),
                amount,
            );
        }
    }
}

#[contract(
    throws(AirspaceError, thruput_erc20_if::ERC20Error),
    emits(Booked, Cancelled, Cleared)
)]
impl Airspace {
    /// Start the sky. Call it in the transaction that deploys the contract.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// terms first. It needs nothing more: every booking pays for what it stores, in its own
    /// transaction.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            AirspaceError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), AirspaceError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    /// Book a flight on `plan`, for the caller. Returns its id: see [`flight_id`].
    ///
    /// The plan departs at least `lead` slots after this block's, arrives at most `horizon` after
    /// it, and stays inside the sky and out of its zones. Every spot it holds must have room as
    /// this block began, and the runtime admits the booking only if every spot still has room
    /// with the rest of the block's bookings.
    ///
    /// The caller pays `price` for each spot, in the currency, to the treasury. In native tokens,
    /// it pays the item fee for the flight, for each room it is the first to use, and once more as
    /// the bounty for clearing the flight. Both on allowances. Give it [`BOOK_GAS`].
    pub fn book(&mut self, plan: Plan) -> FlightId {
        let terms = self.load();
        let spots = Self::spots_of(&terms, &plan);
        let operator = get_caller();
        let id = flight_id(&get_current_address(), &operator, &plan);
        {
            let mut record = self.flights.at_mut(&id);
            ensure(
                record.try_get().none_if_missing().is_none(),
                AirspaceError::AlreadyBooked,
            );
            // Exclusive, so that of two bookings of one plan in one block, one lands.
            record.set_exclusive(&Flight {
                operator,
                plan: plan.clone(),
            });
        }
        let mut stored = 1;
        for spot in &spots {
            stored += self.take(&terms, spot);
        }

        // `initialize` checked that these fit.
        let paid = terms.price * spots.len() as i128;
        if paid > 0 {
            terms
                .currency
                .client()
                .transfer_from(&operator, &terms.treasury, paid);
        }
        Self::charge(&operator, Self::fees(&terms, stored));
        log_event(&Booked {
            flight: id,
            operator,
            plan,
            held: spots.len() as u32,
            paid,
        });
        id
    }

    /// Cancel flight `id`, before the slot it departs in. Only its operator may. Its spots have
    /// room again from the next block. The price is not paid back.
    pub fn cancel(&mut self, id: FlightId) {
        let terms = self.load();
        let flight = self.flight_of(&id);
        ensure(get_caller() == flight.operator, AirspaceError::NotOperator);
        ensure(
            Self::current_slot(&terms) < flight.plan.depart,
            AirspaceError::Departed,
        );
        // Exclusive, so that of two cancellations in one block, which both found the flight, one
        // lands: else both would give its room back.
        self.flights.at_mut(&id).delete_exclusive();
        let spots = terms.sky.held(&flight.plan).expect("a booked plan");
        for spot in &spots {
            // Before the flight departs, its rooms are still set for its slots: no booking can
            // reach a ring past them yet.
            self.rooms
                .at_mut(&Self::room_key(&terms, spot))
                .free
                .consume_capacity(-1);
        }
        log_event(&Cancelled {
            flight: id,
            operator: flight.operator,
        });
    }

    /// Delete the record of flight `id`, once it has landed: after its arrival slot. Anyone may.
    /// Pays the caller the bounty its booking left, an item fee in native tokens. Returns the
    /// amount.
    ///
    /// The record's storage comes back to the sky too, but only once the block ends: too late to
    /// pay the bounty from. So the booking pays it in advance.
    pub fn clear(&mut self, id: FlightId) -> i128 {
        let terms = self.load();
        let flight = self.flight_of(&id);
        ensure(
            Self::current_slot(&terms) > flight.plan.arrival(),
            AirspaceError::NotLanded,
        );
        // Exclusive, so that of two clearings in one block, one lands and is paid.
        self.flights.at_mut(&id).delete_exclusive();
        let clearer = get_caller();
        if terms.item_fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&clearer, terms.item_fee);
        }
        log_event(&Cleared {
            flight: id,
            clearer,
            paid: terms.item_fee,
        });
        terms.item_fee
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// The slot this block is in.
    pub fn now(&self) -> u64 {
        Self::current_slot(&self.load())
    }

    pub fn flight(&self, id: FlightId) -> Option<Flight> {
        self.flights.at(&id).try_get().none_if_missing()
    }

    /// How many more flights may hold `spot`, as of this block's start: `None` for a slot outside
    /// the window from this block's to the horizon, whose room may serve another slot, and 0 for
    /// a cell outside the sky or in a zone.
    pub fn free(&self, spot: Spot) -> Option<u32> {
        let terms = self.load();
        let now = Self::current_slot(&terms);
        if spot.slot < now || spot.slot > now.saturating_add(terms.horizon) {
            return None;
        }
        if !terms.sky.inside(spot.cell) || terms.sky.restricted(spot.cell) {
            return Some(0);
        }
        Some(self.free_at(&terms, &spot).0)
    }

    /// What booking `plan` would hold and pay, and whether it fits, as of this block's start.
    /// Throws as `book` would for a plan outside the window or the sky.
    pub fn quote(&self, plan: Plan) -> Quote {
        let terms = self.load();
        let spots = Self::spots_of(&terms, &plan);
        let mut stored = 1;
        let mut fits = true;
        for spot in &spots {
            let (free, new) = self.free_at(&terms, spot);
            fits &= free > 0;
            if new {
                stored += 2;
            }
        }
        Quote {
            held: spots.len() as u32,
            price: terms.price * spots.len() as i128,
            fee: Self::fees(&terms, stored),
            fits,
        }
    }
}
