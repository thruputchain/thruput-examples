use crate::cell;
use crate::physics::{self, Body, Fate, MAX_SATELLITES};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Balance, CapacityConstraint, Map, NNInt, RCQ, Value};
use thruput_sdk::*;

/// How many ticks ahead of the integrated world a push can land. A push lands in the tick after
/// the current one, so once the world is this many ticks behind, pushes wait for a crank. Each
/// satellite slot keeps one push cell per axis for each of these ticks; see [`cell`].
pub const RING: u64 = 8;

/// The most ticks one crank integrates. A crank that is owed more does this many, and the next
/// crank does the rest. With a full sky and pushes in every tick, this many ticks take about 31
/// million gas; with no pushes, about 11 million. See the README's table.
pub const MAX_TICKS_PER_CRANK: u64 = 8;

/// How many satellites a flight holds. Satellites are stored eight to an item, a flight, because
/// the crank reads and writes every one of them, and each item read or written costs about as much
/// gas as a satellite's physics for a tick.
pub const FLIGHT_SIZE: usize = 8;

/// A push unit, in velocity: 1/1,600 of the speed of a circular orbit at a quarter of the edge.
pub const PUSH_UNIT: i64 = 1 << 10;

/// The most push units one push gives along each axis: 1,024 units is about 64% of that circular
/// speed.
pub const MAX_PUSH: u32 = 1 << 10;

/// The most a tick's pushes can change a satellite's velocity along each axis, however many push
/// it. It is ten times escape speed at the launch ring's inner edge, so a larger sum would only
/// throw the satellite out of the world sooner. It keeps velocities, and so positions, far inside
/// their integers.
pub const MAX_TICK_PUSH: i64 = 1 << 24;

/// A launch starts at least this far from the star.
pub const LAUNCH_MIN: i64 = 1 << 26;

/// A launch starts at most this far from the star.
pub const LAUNCH_MAX: i64 = 1 << 29;

/// The fastest a launch can be along each axis: fast enough to escape from anywhere it can start.
pub const MAX_LAUNCH_SPEED: i64 = 1 << 23;

/// Each tick pays out `pot >> PAYOUT_SHIFT`, 1/1,024 of the pot, if any satellite is up. So the
/// pot halves in about 710 ticks with nothing paid in.
pub const PAYOUT_SHIFT: u32 = 10;

/// The crank keeps `payout >> CRANK_SHIFT`, an eighth of each tick's payout. The satellites in
/// the sky share the rest equally.
pub const CRANK_SHIFT: u32 = 3;

/// The largest launch fee a world can charge, in native token units.
pub const MAX_LAUNCH_FEE: i128 = 1 << 100;

/// The largest price a push unit can have, in native token units. A push costs at most
/// `2 * MAX_PUSH` units, so its price fits easily.
pub const MAX_PUSH_PRICE: i128 = 1 << 80;

const SLOTS: usize = MAX_SATELLITES;
const FLIGHTS: usize = SLOTS / FLIGHT_SIZE;
const RING_LEN: usize = RING as usize;

/// The network's storage prices, in native token units: `item` for each item stored, `per_byte`
/// for each byte of a stored value, and `queue_entry` for each queued launch. Read them from the
/// network's cost model (`baseDataItemCost`, `bytestringCostPerByte` and `rcqCostPerEntry`) when
/// the world starts.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prices {
    pub item: u64,
    pub per_byte: u32,
    pub queue_entry: u64,
}

/// The most bytes a stored [`Flight`] takes.
pub const FLIGHT_BYTES: u32 = 656;

/// The most bytes a stored [`Config`] or [`World`] takes.
pub const HEADER_BYTES: u32 = 80;

impl Prices {
    /// What storing one item of `bytes` bytes costs. An integer is an item of no bytes.
    pub fn item_cost(&self, bytes: u32) -> i128 {
        i128::from(self.item) + i128::from(self.per_byte) * i128::from(bytes)
    }

    /// What a launch pays toward storage, on top of its fee: the queue's block item, which a
    /// launch may be the first in its block to need, its own entry, and the integer that holds
    /// its owner's earnings.
    pub fn launch(&self) -> i128 {
        2 * self.item_cost(0) + i128::from(self.queue_entry)
    }

    /// What starting a world stores: its config and world, every flight of satellites, every
    /// push cell and push count, and the count of free seats.
    pub fn world(&self) -> i128 {
        let integers = (SLOTS * RING_LEN * 2 + RING_LEN + 1) as i128;
        2 * self.item_cost(HEADER_BYTES)
            + FLIGHTS as i128 * self.item_cost(FLIGHT_BYTES)
            + integers * self.item_cost(0)
    }
}

/// What a world charges, and how fast its clock runs.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terms {
    /// How long a tick is. At least a second.
    pub tick: TimeSpan,
    /// Native tokens a launch puts in the pot.
    pub launch_fee: i128,
    /// Native tokens a push puts in the pot for each push unit along each axis.
    pub push_price: i128,
    pub prices: Prices,
}

/// A world's terms, and the timepoint its tick 0 began.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub terms: Terms,
    pub origin: TimePoint,
}

/// Where the simulation is.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct World {
    /// The last tick integrated: the satellites stand where its last substep left them.
    pub tick: u64,
    /// The id the next satellite placed takes. Ids start at 1, and 0 marks an empty slot.
    pub next_id: u32,
    /// How many satellites are up.
    pub live: u32,
}

/// A satellite, or an empty slot if its `id` is 0.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Satellite {
    pub id: u32,
    pub owner: ContractAddress,
    /// The tick it was placed in.
    pub born: u64,
    pub body: Body,
}

impl Satellite {
    /// An empty slot. A flight of them stores smaller than a full one, and [`Prices::world`] pays
    /// for a full one, so what a world starts with covers its flights however full they get.
    pub const EMPTY: Satellite = Satellite {
        id: 0,
        owner: ContractAddress::new([0; 32]),
        born: 0,
        body: Body {
            x: 0,
            y: 0,
            vx: 0,
            vy: 0,
        },
    };
}

/// Eight satellite slots, stored together.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flight {
    pub satellites: [Satellite; FLIGHT_SIZE],
}

/// A launch waiting in the queue for its tick.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The tick it is placed in: the tick after the one it was sent in.
    pub tick: u64,
    pub owner: ContractAddress,
    pub body: Body,
}

/// A satellite in the sky, as [`OrbitClient::sky`] lists it.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sighting {
    pub slot: u32,
    pub id: u32,
    pub body: Body,
}

/// The pushes waiting for a satellite in a tick, in push units along each axis.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    pub dx: i64,
    pub dy: i64,
}

#[contract_exception]
pub enum OrbitError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The tick is shorter than a second, or a fee or price is negative or past its maximum.
    InvalidTerms = 3,
    /// A launch must start between [`LAUNCH_MIN`] and [`LAUNCH_MAX`] from the star, no faster
    /// than [`MAX_LAUNCH_SPEED`] along either axis.
    InvalidLaunch = 4,
    /// The slot is empty, or holds a satellite with another id.
    NoSuchSatellite = 5,
    /// A push must be nonzero, and at most [`MAX_PUSH`] along each axis.
    InvalidPush = 6,
    /// The world is [`RING`] ticks behind the clock, so a push would land where an earlier tick's
    /// pushes still wait. Crank first.
    Behind = 7,
    NothingToClaim = 8,
}

#[derive(Event, Clone, Debug)]
pub struct Queued {
    #[topic]
    pub owner: ContractAddress,
    pub tick: u64,
}

#[derive(Event, Clone, Debug)]
pub struct Launched {
    #[topic]
    pub id: u32,
    #[topic]
    pub owner: ContractAddress,
    pub slot: u32,
    pub tick: u64,
}

#[derive(Event, Clone, Debug)]
pub struct Pushed {
    #[topic]
    pub id: u32,
    #[topic]
    pub pusher: ContractAddress,
    pub tick: u64,
    pub dx: i32,
    pub dy: i32,
}

#[derive(Event, Clone, Debug)]
pub struct Lost {
    #[topic]
    pub id: u32,
    #[topic]
    pub owner: ContractAddress,
    pub tick: u64,
    pub substep: u32,
    pub fate: Fate,
}

#[derive(Event, Clone, Debug)]
pub struct Cranked {
    #[topic]
    pub cranker: ContractAddress,
    pub from: u64,
    pub to: u64,
    pub reward: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub owner: ContractAddress,
    pub amount: i128,
}

/// A shared sky: anyone launches a satellite or pushes one, and anyone cranks the physics.
///
/// Players never conflict with each other or with the crank. A push adds to a cell labelled for
/// the tick it lands in; a launch inserts into a queue; and the crank reads only cells and queue
/// entries for ticks that no longer take any. The crank is the one writer of the sky, and it locks
/// [`World`] so that one crank a block runs.
#[thruput_sdk::storage]
pub struct Orbit {
    config: Value<Config>,
    world: Value<World>,
    // Slot s is satellite s % FLIGHT_SIZE of flight s / FLIGHT_SIZE.
    flights: Array<Value<Flight>, FLIGHTS>,
    // [slot][tick % RING][axis]: the pushes on a satellite in a tick. See `cell`.
    pushes: Array<Array<Array<NNInt, 2>, RING_LEN>, SLOTS>,
    // [tick % RING]: how many pushes land in a tick, labelled like a push cell for satellite 0.
    // The crank reads the push cells of a tick only if some push lands in it.
    pushed: Array<NNInt, RING_LEN>,
    launches: RCQ<Launch>,
    // Free seats: slots that are neither filled nor promised to a queued launch. A launch takes
    // one; a loss gives one back. The runtime keeps the count from going below zero when it packs
    // a block, so every queued launch has a slot waiting.
    seats: CapacityConstraint,
    // Native tokens held for future payouts.
    pot: Balance,
    // Native tokens paid out to each owner and not yet claimed.
    earnings: Map<ContractAddress, Balance>,
}

impl Orbit {
    // The config of a started world.
    fn started(&self) -> Config {
        self.config
            .try_get()
            .none_if_missing()
            .or_throw(OrbitError::NotInitialized)
    }

    // The current tick, by the clock.
    fn now(config: &Config) -> u64 {
        // A world's origin is the block it started in, so later blocks are never before it.
        time::period_at(config.origin, config.terms.tick, get_block_timepoint())
            .map(|p| p.index)
            .unwrap_or(0)
    }

    // Take `amount` native tokens from the caller, on the allowance it has granted this contract.
    fn collect(amount: i128) {
        if amount > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &get_caller(),
                &get_current_address(),
                amount,
            );
        }
    }

    fn satellite_at(&self, slot: usize) -> Satellite {
        self.flights
            .at((slot / FLIGHT_SIZE) as u32)
            .get()
            .satellites[slot % FLIGHT_SIZE]
    }

    // Add `amount` to a cell for `tick` and satellite `id`.
    fn add_to_cell(cell: &mut NNInt, tick: u64, id: u32, amount: i128) {
        if cell::label_of(cell.get()) != cell::label(tick, id) {
            // Start the cell over for this tick and satellite. Every push in this block sees the
            // same old label and sets the same value, so the sets do not conflict.
            cell.set(cell::empty(tick, id));
        }
        cell.inc(amount);
    }

    fn add_push(&mut self, slot: u32, tick: u64, id: u32, axis: u32, units: i32) {
        let mut ring = self.pushes.at_mut(slot);
        let mut cells = ring.at_mut((tick % RING) as u32);
        Self::add_to_cell(&mut cells.at_mut(axis), tick, id, i128::from(units));
    }

    // Whether any push lands in `tick`.
    fn any_pushes(&self, tick: u64) -> bool {
        cell::sum_for(self.pushed.at((tick % RING) as u32).get(), tick, 0) > 0
    }

    // The pushes on the satellite in `slot` with `id`, for `tick`, as a change in velocity.
    fn pushes_for(&self, slot: usize, tick: u64, id: u32) -> (i64, i64) {
        let ring = self.pushes.at(slot as u32);
        let cells = ring.at((tick % RING) as u32);
        let along = |axis: u32| {
            let units = cell::sum_for(cells.at(axis).get(), tick, id);
            // A sum of pushes is under 2^63 units, and saturates in velocity.
            (units.saturating_mul(PUSH_UNIT)).clamp(-MAX_TICK_PUSH, MAX_TICK_PUSH)
        };
        (along(0), along(1))
    }

    fn validate(terms: &Terms) -> bool {
        terms.tick >= TimeSpan::from_secs(1)
            && (0..=MAX_LAUNCH_FEE).contains(&terms.launch_fee)
            && (0..=MAX_PUSH_PRICE).contains(&terms.push_price)
    }
}

#[contract(
    throws(OrbitError),
    emits(Queued, Launched, Pushed, Lost, Cranked, Claimed)
)]
impl Orbit {
    /// Start the world, with its tick 0 beginning now. Callable once: deploy and initialize in
    /// one transaction, so that nobody else starts it first.
    ///
    /// The contract must already hold the native tokens for what it stores here,
    /// [`Prices::world`]. Every later call pays for what it adds.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            OrbitError::AlreadyInitialized,
        );
        ensure(Self::validate(&terms), OrbitError::InvalidTerms);
        self.config.set(&Config {
            terms,
            origin: get_block_timepoint(),
        });
        self.world.set(&World {
            tick: 0,
            next_id: 1,
            live: 0,
        });
        for flight in 0..FLIGHTS as u32 {
            self.flights.at_mut(flight).set(&Flight {
                satellites: [Satellite::EMPTY; FLIGHT_SIZE],
            });
        }
        // Every cell starts at 0: labelled for tick 0 and id 0, which no push ever has.
        for tick in 0..RING as u32 {
            self.pushed.at_mut(tick).set(0);
            for slot in 0..SLOTS as u32 {
                for axis in 0..2 {
                    self.pushes.at_mut(slot).at_mut(tick).at_mut(axis).set(0);
                }
            }
        }
        self.seats.set_capacity(SLOTS as i128);
    }

    /// Queue a satellite to be placed at `body` in the next tick, and return that tick. The caller
    /// owns it, and pays the launch fee into the pot, and [`Prices::launch`] toward storage.
    ///
    /// The satellite must start between [`LAUNCH_MIN`] and [`LAUNCH_MAX`] from the star, and be
    /// no faster than [`MAX_LAUNCH_SPEED`] along each axis.
    ///
    /// The launch takes a free seat, and the runtime refuses a launch that would take more seats
    /// than are free: a launch into a full sky fails when its block is packed, and is left out
    /// with nothing written. Its sender can send it again once a satellite is lost.
    pub fn launch(&mut self, body: Body) -> u64 {
        let config = self.started();
        // `unsigned_abs`, not `abs`: `i64::MIN.abs()` overflows, and on a chain it wraps to a
        // negative number that would pass these checks.
        let within = |c: i64, limit: i64| c.unsigned_abs() <= limit as u64;
        ensure(
            within(body.x, LAUNCH_MAX)
                && within(body.y, LAUNCH_MAX)
                && within(body.vx, MAX_LAUNCH_SPEED)
                && within(body.vy, MAX_LAUNCH_SPEED),
            OrbitError::InvalidLaunch,
        );
        // Within LAUNCH_MAX in each axis, each square is under 2^58.
        let r2 = body.x as i128 * body.x as i128 + body.y as i128 * body.y as i128;
        let square = |r: i64| r as i128 * r as i128;
        ensure(
            (square(LAUNCH_MIN)..=square(LAUNCH_MAX)).contains(&r2),
            OrbitError::InvalidLaunch,
        );

        let tick = Self::now(&config) + 1;
        let owner = get_caller();
        Self::collect(config.terms.launch_fee + config.terms.prices.launch());
        self.pot.lazy_increase(config.terms.launch_fee);
        // Not checked here: the runtime checks the merged count when it packs the block.
        self.seats.consume_capacity(1);
        self.launches.insert(&Launch { tick, owner, body });
        log_event(&Queued { owner, tick });
        tick
    }

    /// Push the satellite in `slot`, which must have `id`, by `(dx, dy)` push units, and return
    /// the tick the push lands in: the next one. Anyone can push any satellite. The caller pays
    /// `push_price` for each unit along each axis, into the pot.
    ///
    /// Every push on a satellite in a tick adds up, in whatever order, and the sum changes the
    /// satellite's velocity at the start of that tick. If the satellite is lost before then, the
    /// push is lost with it.
    pub fn push(&mut self, slot: u32, id: u32, dx: i32, dy: i32) -> u64 {
        let config = self.started();
        ensure(
            dx.unsigned_abs() <= MAX_PUSH && dy.unsigned_abs() <= MAX_PUSH && (dx, dy) != (0, 0),
            OrbitError::InvalidPush,
        );
        ensure((slot as usize) < SLOTS, OrbitError::NoSuchSatellite);
        let tick = Self::now(&config) + 1;
        // A push writes the cell its tick shares with the tick RING before it. That tick must
        // already be integrated, so its pushes have been read.
        ensure(tick <= self.world.get().tick + RING, OrbitError::Behind);
        ensure(
            id != 0 && self.satellite_at(slot as usize).id == id,
            OrbitError::NoSuchSatellite,
        );

        let units = i128::from(dx.unsigned_abs() + dy.unsigned_abs());
        let cost = config.terms.push_price * units;
        Self::collect(cost);
        self.pot.lazy_increase(cost);
        for (axis, units) in [(0, dx), (1, dy)] {
            if units != 0 {
                self.add_push(slot, tick, id, axis, units);
            }
        }
        Self::add_to_cell(&mut self.pushed.at_mut((tick % RING) as u32), tick, 0, 1);
        log_event(&Pushed {
            id,
            pusher: get_caller(),
            tick,
            dx,
            dy,
        });
        tick
    }

    /// Integrate the ticks the clock has reached, up to [`MAX_TICKS_PER_CRANK`] of them, and
    /// return the tick the world is now at. Anyone can crank, and the caller is paid an eighth of
    /// each tick's payout.
    ///
    /// Each tick places the launches queued for it, applies the pushes that land in it, moves
    /// every satellite through [`physics::SUBSTEPS`] substeps, and then pays out 1/1,024 of the
    /// pot: an eighth to the caller, and the rest shared by the satellites still up.
    ///
    /// Ticks with nothing in the sky and no launch due are skipped, and do not count toward the
    /// limit. A crank with nothing owed writes nothing. Of two cranks in one block, one commits
    /// and the other is left out, because each locks [`World`].
    pub fn crank(&mut self) -> u64 {
        let config = self.started();
        let now = Self::now(&config);
        let mut world = self.world.get();
        if world.tick >= now {
            return world.tick;
        }
        let from = world.tick;

        let before: [Flight; FLIGHTS] =
            core::array::from_fn(|flight| self.flights.at(flight as u32).get());
        let mut sky: [Satellite; SLOTS] =
            core::array::from_fn(|slot| before[slot / FLIGHT_SIZE].satellites[slot % FLIGHT_SIZE]);
        let pot_before = self.pot.get();
        let mut pot = pot_before;
        let mut paid: Vec<(ContractAddress, i128)> = Vec::new();
        let mut reward = 0i128;
        let mut freed = 0i128;

        let mut budget = MAX_TICKS_PER_CRANK;
        while world.tick < now && budget > 0 {
            if world.live == 0 {
                // Nothing moves and nothing is paid in an empty sky: skip to the tick before the
                // next launch is due, or to the clock.
                match self.launches.try_peek().none_if_missing() {
                    Some(next) if next.tick <= now => world.tick = world.tick.max(next.tick - 1),
                    _ => {
                        world.tick = now;
                        break;
                    }
                }
            }
            world.tick += 1;
            budget -= 1;
            let tick = world.tick;

            // Place the launches queued for this tick, in queue order, in the lowest free slots.
            // Queued launches are all for later ticks than any integrated, and in tick order.
            while let Some(next) = self.launches.try_peek().none_if_missing() {
                if next.tick > tick {
                    break;
                }
                // Every queued launch holds a seat, so a slot is free. Ids run out after 2^32 - 1
                // satellites, more than four years of a full sky's worth a tick at one-second
                // ticks; then launches wait in the queue for good, rather than an id wrapping to 0.
                let Some(slot) = sky.iter().position(|s| s.id == 0) else {
                    break;
                };
                if world.next_id == u32::MAX {
                    break;
                }
                let launch = self.launches.consume();
                sky[slot] = Satellite {
                    id: world.next_id,
                    owner: launch.owner,
                    born: tick,
                    body: launch.body,
                };
                log_event(&Launched {
                    id: world.next_id,
                    owner: launch.owner,
                    slot: slot as u32,
                    tick,
                });
                world.next_id += 1;
                world.live += 1;
            }

            // Apply the pushes that land in this tick, if any do.
            if self.any_pushes(tick) {
                for (slot, satellite) in sky.iter_mut().enumerate() {
                    if satellite.id != 0 {
                        let (dvx, dvy) = self.pushes_for(slot, tick, satellite.id);
                        satellite.body.vx += dvx;
                        satellite.body.vy += dvy;
                    }
                }
            }

            // Move everything, and lose what falls, escapes or collides.
            let mut bodies: [Option<Body>; SLOTS] =
                core::array::from_fn(|slot| (sky[slot].id != 0).then_some(sky[slot].body));
            let mut losses: [Option<(u32, Fate)>; SLOTS] = [None; SLOTS];
            physics::advance(&mut bodies, |slot, substep, fate| {
                losses[slot] = Some((substep, fate));
            });
            for slot in 0..SLOTS {
                if let Some(body) = bodies[slot] {
                    sky[slot].body = body;
                } else if let Some((substep, fate)) = losses[slot] {
                    log_event(&Lost {
                        id: sky[slot].id,
                        owner: sky[slot].owner,
                        tick,
                        substep,
                        fate,
                    });
                    sky[slot] = Satellite::EMPTY;
                    world.live -= 1;
                    freed += 1;
                }
            }

            // Pay out.
            if world.live > 0 {
                let payout = pot >> PAYOUT_SHIFT;
                let cut = payout >> CRANK_SHIFT;
                let share = (payout - cut) / i128::from(world.live);
                for satellite in sky.iter().filter(|s| s.id != 0) {
                    match paid.iter_mut().find(|(owner, _)| *owner == satellite.owner) {
                        Some((_, amount)) => *amount += share,
                        None => paid.push((satellite.owner, share)),
                    }
                }
                reward += cut;
                pot -= cut + share * i128::from(world.live);
            }
        }

        for (flight, was) in before.iter().enumerate() {
            let updated = Flight {
                satellites: core::array::from_fn(|i| sky[flight * FLIGHT_SIZE + i]),
            };
            if updated != *was {
                self.flights.at_mut(flight as u32).set(&updated);
            }
        }
        // The lock: of two cranks in one block, the second conflicts here and is left out.
        self.world.set_exclusive(&world);
        // The pot as of this block's start pays, so launches and pushes in this block merge.
        self.pot.decrease(pot_before - pot);
        for (owner, amount) in paid {
            if amount > 0 {
                self.earnings.at_mut(&owner).lazy_increase(amount);
            }
        }
        // Negative consumption gives seats back.
        self.seats.consume_capacity(-freed);
        let cranker = get_caller();
        if reward > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&cranker, reward);
        }
        log_event(&Cranked {
            cranker,
            from: from + 1,
            to: world.tick,
            reward,
        });
        world.tick
    }

    /// Pay the caller everything it has earned, and return how much.
    pub fn claim(&mut self) -> i128 {
        let owner = get_caller();
        let amount = self.earnings.at(&owner).get();
        ensure(amount > 0, OrbitError::NothingToClaim);
        self.earnings.at_mut(&owner).decrease(amount);
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&owner, amount);
        log_event(&Claimed { owner, amount });
        amount
    }

    pub fn config(&self) -> Config {
        self.started()
    }

    pub fn world(&self) -> World {
        self.world
            .try_get()
            .none_if_missing()
            .or_throw(OrbitError::NotInitialized)
    }

    /// The current tick, by the clock. Launches and pushes sent now land in the next one.
    pub fn now_tick(&self) -> u64 {
        Self::now(&self.started())
    }

    pub fn satellite(&self, slot: u32) -> Satellite {
        ensure((slot as usize) < SLOTS, OrbitError::NoSuchSatellite);
        self.satellite_at(slot as usize)
    }

    /// The satellites up in flights `flight` and `flight + 1`, which hold slots `8 * flight` to
    /// `8 * flight + 15`, as of the last tick integrated. `sky(0)` and `sky(2)` list them all.
    pub fn sky(&self, flight: u32) -> VecM<Sighting, 16> {
        let first = (flight as usize).min(FLIGHTS);
        let flights = first..(first + 2).min(FLIGHTS);
        let mut sightings = Vec::new();
        for flight in flights {
            let satellites = self.flights.at(flight as u32).get().satellites;
            for (i, s) in satellites.iter().enumerate().filter(|(_, s)| s.id != 0) {
                sightings.push(Sighting {
                    slot: (flight * FLIGHT_SIZE + i) as u32,
                    id: s.id,
                    body: s.body,
                });
            }
        }
        VecM(sightings)
    }

    /// The pushes waiting to land on the satellite in `slot` in `tick`.
    pub fn pending(&self, slot: u32, tick: u64) -> Pending {
        let id = self.satellite(slot).id;
        let ring = self.pushes.at(slot);
        let cells = ring.at((tick % RING) as u32);
        Pending {
            dx: cell::sum_for(cells.at(0).get(), tick, id),
            dy: cell::sum_for(cells.at(1).get(), tick, id),
        }
    }

    /// Native tokens held for future payouts.
    pub fn pot(&self) -> i128 {
        self.pot.get()
    }

    /// Native tokens paid out to `owner` and not yet claimed.
    pub fn earnings(&self, owner: &ContractAddress) -> i128 {
        self.earnings.at(owner).get()
    }

    /// Seats free for launches: slots neither filled nor promised to a queued launch.
    pub fn seats(&self) -> i128 {
        self.seats.get_remaining_capacity()
    }
}
