use crate::flow::{self, Column, GridError, Line, MAX_BUSES, MAX_LINES, SHIFT_BITS};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::deletable::Deletable;
use thruput_sdk::storage::{Array, Balance, CapacityConstraint, Map, Node, Value};
use thruput_sdk::*;

/// The shortest delivery period: a minute.
pub const MIN_PERIOD_SECS: u64 = 60;

/// The longest delivery period: a day.
pub const MAX_PERIOD_SECS: u64 = 86_400;

/// The largest line limit, and the most watts one call can offer or buy: about a terawatt.
pub const MAX_WATTS: u64 = 1 << 40;

// Each line has a room for each direction (see `rooms_of`). Rooms are in flow units, watts times
// `SHIFT_ONE`.
const ROOMS: usize = 2 * MAX_LINES as usize;

/// Line `line`'s two rooms: `(forward, backward)`, for flow from its `from` bus to its `to` bus,
/// and for flow the other way.
fn rooms_of(line: u32) -> (u32, u32) {
    (2 * line, 2 * line + 1)
}

const SECS_PER_HOUR: i128 = 3_600;

/// A grid and its market's terms, fixed when the grid is built.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terms {
    /// How many buses there are, from 2 to [`MAX_BUSES`]. Bus 0 is the reference bus.
    pub buses: u32,

    /// The lines between them, which must join every bus into one grid. Line `l` is the `l`th.
    pub lines: VecM<Line, MAX_LINES>,

    /// How long a delivery period is, in seconds: from [`MIN_PERIOD_SECS`] to
    /// [`MAX_PERIOD_SECS`]. A trade delivers its watts for one whole period.
    pub period_secs: u64,

    /// When period 0 starts. Period `p` starts `p * period_secs` later.
    pub origin: TimePoint,

    /// The network charge, in native tokens per watt-hour that a trade puts on each line, paid to
    /// the operator. A trade that crosses two lines pays it twice.
    pub tariff: u64,
}

/// A grid: its terms, and who runs it.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    /// Who built the grid: it registers meters, opens periods, and collects the network charge.
    pub operator: ContractAddress,
    pub terms: Terms,
}

/// A seller's offer for one period.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    /// Native tokens per watt-hour. Zero if there is no offer.
    pub price: u64,
    /// The watts still for sale.
    pub watts: i128,
}

/// One line in one period, as of the block's start.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineState {
    /// The watts the period's trades put on the line, from its `from` bus to its `to` bus, net:
    /// negative if more flows the other way.
    pub flow: i128,
    /// The watts more that trades could put on it from `from` to `to`.
    pub forward: i128,
    /// The watts more that trades could put on it from `to` to `from`.
    pub backward: i128,
}

/// What a trade costs.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    /// Native tokens to the seller, for the energy.
    pub energy: i128,
    /// Native tokens to the operator, for the lines.
    pub network: i128,
}

#[contract_exception]
pub enum MicrogridError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// A period length, or a line limit, out of range.
    InvalidTerms = 3,
    /// Too few or too many buses or lines, or a line that is not one: see [`flow::check_grid`].
    InvalidGrid = 4,
    /// Some bus has no route to bus 0.
    Disconnected = 5,
    NotOperator = 6,
    NoSuchBus = 7,
    /// The caller, or the seller named, has no meter on the grid.
    NotAMeter = 8,
    /// Trading for the period has closed: it has started.
    PeriodStarted = 9,
    /// The operator has not opened the period, or it has been closed.
    PeriodNotOpen = 10,
    AlreadyOpen = 11,
    /// Trading for the period is still open.
    PeriodNotStarted = 12,
    /// The seller has no offer for the period.
    NoOffer = 13,
    /// The seller's price is above the buyer's limit.
    PriceMoved = 14,
    /// The seller has fewer watts left for sale, or fewer to withdraw.
    NotEnoughWatts = 15,
    /// Some line has no room for the flow the trade would put on it.
    LineFull = 16,
    /// A price of zero, or watts that are zero or above [`MAX_WATTS`].
    InvalidAmount = 17,
    /// A meter cannot buy from itself.
    SelfTrade = 18,
    NoSuchLine = 19,
}

#[derive(Event, Clone, Debug)]
pub struct Registered {
    #[topic]
    pub meter: ContractAddress,
    pub bus: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Opened {
    #[topic]
    pub period: u64,
}

#[derive(Event, Clone, Debug)]
pub struct Offered {
    #[topic]
    pub seller: ContractAddress,
    #[topic]
    pub period: u64,
    pub price: u64,
    /// The watts this offer added to those for sale.
    pub watts: i128,
}

/// A trade: `seller`'s meter puts `watts` into the grid at bus `from` for the whole period, and
/// `buyer`'s takes them out at bus `to`. The schedule the meters settle against.
#[derive(Event, Clone, Debug)]
pub struct Traded {
    #[topic]
    pub seller: ContractAddress,
    #[topic]
    pub buyer: ContractAddress,
    pub period: u64,
    pub from: u32,
    pub to: u32,
    pub watts: i128,
    pub price: u64,
    pub energy: i128,
    pub network: i128,
}

/// A period's market: whether it is open, and the room each line has left, each way.
#[derive(Storage)]
struct Period {
    open: Value<bool>,
    room: Array<CapacityConstraint, ROOMS>,
}

/// A seller's offer for one period: a price, and the watts still for sale.
#[derive(Storage)]
struct StoredOffer {
    price: Value<u64>,
    watts: Balance,
}

/// A power market on a grid the contract models, where no block of trades can overload a line.
///
/// The operator builds the grid from its buses and lines, and the contract works out, from the
/// grid's shape, what share of each watt sent between two buses crosses each line (see
/// [`flow`]). Meters are registered at buses. For each delivery period the operator opens, sellers
/// offer watts at a price, and buyers take them.
///
/// Each line's limit, in a period, is two `CapacityConstraint`s: the room left on it each way. A
/// trade puts some flow on each line, one way or the other. It takes that much from the room that
/// way, and adds it to the room the other way, since it pushes against whatever flows back. Trades
/// never read and rewrite a flow total, so any number of them land in one block, and the runtime
/// admits a block's trades while every room stays at or above zero. What a trade adds to a room
/// counts from the next block.
///
/// Every trade in a period lasts the whole period, so the flows a period's trades put on a line
/// are all there together, and a trade can rely on the counterflow of another. A seller's watts
/// for sale are a `Balance` that buys only subtract from, so they cannot be oversold either.
#[thruput_sdk::storage]
pub struct Microgrid {
    grid: Value<Grid>,

    // Bus `k`'s shift factors: written once, when the grid is built.
    shifts: Array<Value<Column>, { MAX_BUSES as usize }>,

    // The bus each meter is at. Written only by the operator.
    meters: Map<ContractAddress, Value<u32>>,

    periods: Map<u64, Node<Period>>,

    offers: Map<ContractAddress, Map<u64, Node<StoredOffer>>>,
}

impl Microgrid {
    fn load(&self) -> Grid {
        self.grid
            .try_get()
            .none_if_missing()
            .or_throw(MicrogridError::NotInitialized)
    }

    fn load_as_operator(&self) -> Grid {
        let grid = self.load();
        ensure(get_caller() == grid.operator, MicrogridError::NotOperator);
        grid
    }

    fn bus_of(&self, meter: &ContractAddress) -> u32 {
        self.meters
            .at(meter)
            .try_get()
            .none_if_missing()
            .or_throw(MicrogridError::NotAMeter)
    }

    // When period `period` starts, if that is a time at all.
    fn start(terms: &Terms, period: u64) -> Option<TimePoint> {
        period
            .checked_mul(terms.period_secs)
            .and_then(|secs| terms.origin.checked_add(TimeSpan::from_secs(secs)))
    }

    // Whether period `period` has started, which is when its trading closes. A period too far off
    // to have a start never starts, and `open` refuses it.
    fn started(terms: &Terms, period: u64) -> bool {
        Self::start(terms, period).is_some_and(|start| get_block_timepoint() >= start)
    }

    fn opened(&self, period: u64) -> bool {
        self.periods
            .at(&period)
            .open
            .try_get()
            .none_if_missing()
            .is_some()
    }

    // Trading for `period` is open: the operator has opened it, and it has not started.
    fn require_trading(&self, terms: &Terms, period: u64) {
        ensure(!Self::started(terms, period), MicrogridError::PeriodStarted);
        ensure(self.opened(period), MicrogridError::PeriodNotOpen);
    }

    fn valid(terms: &Terms) -> bool {
        (MIN_PERIOD_SECS..=MAX_PERIOD_SECS).contains(&terms.period_secs)
            && terms
                .lines
                .iter()
                .all(|line| (1..=MAX_WATTS).contains(&line.limit))
    }

    fn check_watts(watts: u64) {
        ensure(
            (1..=MAX_WATTS).contains(&watts),
            MicrogridError::InvalidAmount,
        );
    }

    // The flow `watts` sent from bus `from` to bus `to` put on each line, in flow units.
    fn flows(&self, from: u32, to: u32, watts: u64) -> Vec<i128> {
        let factors = flow::transfer(&self.shifts.at(from).get(), &self.shifts.at(to).get());
        // A factor is below 2^34 and the watts at most 2^40, so a flow is below 2^74.
        factors
            .into_iter()
            .map(|factor| i128::from(watts) * i128::from(factor))
            .collect()
    }
}

/// What a trade of `watts` for a period of `period_secs` at `price` costs, if it puts `flows` on
/// the lines, under a network charge of `tariff`. Both parts round up: the buyer never pays less
/// than the energy or the lines are worth.
pub fn trade_cost(watts: u64, period_secs: u64, price: u64, tariff: u64, flows: &[i128]) -> Cost {
    // At most 2^40 watts for 2^17 seconds at 2^64 a watt-hour: below 2^121.
    let energy = checked_mul_div_rounding_i128(
        i128::from(watts) * i128::from(period_secs),
        i128::from(price),
        SECS_PER_HOUR,
        Rounding::Ceil,
    );
    // At most 32 flows below 2^74 each, for 2^17 seconds: below 2^96 before the tariff.
    let carried: i128 = flows.iter().map(|flow| flow.abs()).sum();
    let network = checked_mul_div_rounding_i128(
        carried * i128::from(period_secs),
        i128::from(tariff),
        SECS_PER_HOUR << SHIFT_BITS,
        Rounding::Ceil,
    );
    Cost {
        energy: energy.or_throw(MicrogridError::InvalidAmount),
        network: network.or_throw(MicrogridError::InvalidAmount),
    }
}

#[contract(
    throws(MicrogridError, thruput_erc20_if::ERC20Error),
    emits(Registered, Opened, Offered, Traded)
)]
impl Microgrid {
    /// Build the grid. The caller is the operator. Call it in the transaction that deploys the
    /// contract.
    ///
    /// Works out every bus's shift factors from the lines, so the grid must be connected, with
    /// lines that each join two of its buses. The contract stores what the operator's calls
    /// create -- meters and open periods -- and what sellers' offers create, so it needs native
    /// tokens for storage: send them to its address before calling this.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.grid.try_get().none_if_missing().is_none(),
            MicrogridError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), MicrogridError::InvalidTerms);
        let shifts = flow::shift_factors(terms.buses, &terms.lines).unwrap_or_else(|e| {
            throw(match e {
                GridError::Disconnected => MicrogridError::Disconnected,
                GridError::Size | GridError::BadLine | GridError::Overflow => {
                    MicrogridError::InvalidGrid
                }
            })
        });

        self.grid.set_exclusive(&Grid {
            operator: get_caller(),
            terms,
        });
        for (bus, column) in shifts.iter().enumerate() {
            self.shifts.at_mut(bus as u32).set(column);
        }
    }

    /// Put `meter` at bus `bus`, or move it there. Operator only: a meter's bus is where it is
    /// wired in, which the operator knows and the chain cannot check.
    ///
    /// A meter's past trades keep the buses they were made at.
    pub fn register(&mut self, meter: &ContractAddress, bus: u32) {
        let grid = self.load_as_operator();
        ensure(bus < grid.terms.buses, MicrogridError::NoSuchBus);
        self.meters.at_mut(meter).set(&bus);
        log_event(&Registered { meter: *meter, bus });
    }

    /// Open trading for `period`, with each line's whole limit free both ways. Operator only,
    /// before the period starts, and once. A period whose start is past the end of time is
    /// refused: it could never start, so it could never be closed.
    ///
    /// Two opens of one period in one block both write the same rooms, and both commit: a room
    /// set to the same value twice is set once.
    pub fn open(&mut self, period: u64) {
        let terms = self.load_as_operator().terms;
        let start = Self::start(&terms, period).or_throw(MicrogridError::InvalidAmount);
        ensure(get_block_timepoint() < start, MicrogridError::PeriodStarted);
        ensure(!self.opened(period), MicrogridError::AlreadyOpen);

        let mut market = self.periods.at_mut(&period);
        market.open.set(&true);
        for (l, line) in terms.lines.iter().enumerate() {
            let room = i128::from(line.limit) << SHIFT_BITS;
            let (forward, backward) = rooms_of(l as u32);
            market.room.at_mut(forward).set_capacity(room);
            market.room.at_mut(backward).set_capacity(room);
        }
        log_event(&Opened { period });
    }

    /// Offer to sell watts in `period` at `price` native tokens a watt-hour: set the price, and
    /// add `watts` to what is for sale. The caller must be a meter. Until the period starts.
    ///
    /// Buys in this block still pay the old price; the new one holds from the next block. Adding
    /// no watts only changes the price.
    pub fn offer(&mut self, period: u64, price: u64, watts: u64) {
        let terms = self.load().terms;
        let seller = get_caller();
        // Only a meter sells: this throws for anyone else.
        self.bus_of(&seller);
        self.require_trading(&terms, period);
        ensure(price > 0, MicrogridError::InvalidAmount);
        ensure(watts <= MAX_WATTS, MicrogridError::InvalidAmount);

        let mut seller_offers = self.offers.at_mut(&seller);
        let mut offer = seller_offers.at_mut(&period);
        offer.price.set(&price);
        offer.watts.lazy_increase(i128::from(watts));
        log_event(&Offered {
            seller,
            period,
            price,
            watts: i128::from(watts),
        });
    }

    /// Take `watts` back from what is for sale in `period`, if that many are left as of this
    /// block's start. Until the period starts.
    ///
    /// Buys in the same block take from the same watts. The runtime admits them and this together
    /// only while they fit.
    pub fn withdraw(&mut self, period: u64, watts: u64) {
        let terms = self.load().terms;
        let seller = get_caller();
        self.require_trading(&terms, period);
        Self::check_watts(watts);

        let mut seller_offers = self.offers.at_mut(&seller);
        let mut offer = seller_offers.at_mut(&period);
        ensure(
            offer.watts.get() >= i128::from(watts),
            MicrogridError::NotEnoughWatts,
        );
        offer.watts.lazy_decrease(i128::from(watts));
    }

    /// Buy `watts` from `seller` for all of `period`, at the seller's price as of this block's
    /// start, if that is at most `max_price`. The caller must be a meter. Until the period
    /// starts. Returns what the trade cost.
    ///
    /// The energy is paid to the seller, and the network charge to the operator, in native
    /// tokens, on an allowance the caller grants this contract. The trade puts its share of the
    /// watts on every line, and the runtime admits it only if every line still has room for that
    /// with the rest of the block's trades.
    pub fn buy(
        &mut self,
        period: u64,
        seller: &ContractAddress,
        watts: u64,
        max_price: u64,
    ) -> Cost {
        let Grid { operator, terms } = self.load();
        let buyer = get_caller();
        ensure(buyer != *seller, MicrogridError::SelfTrade);
        let to = self.bus_of(&buyer);
        let from = self.bus_of(seller);
        self.require_trading(&terms, period);
        Self::check_watts(watts);

        // The offer as of this block's start: every buy in the block pays the same price, and
        // takes from the same watts. Taking more than are left is refused here; whether the
        // block's buys fit together is the runtime's check.
        let price = {
            let mut seller_offers = self.offers.at_mut(seller);
            let mut offer = seller_offers.at_mut(&period);
            let price = offer.price.try_get().none_if_missing().unwrap_or(0);
            ensure(price > 0, MicrogridError::NoOffer);
            ensure(price <= max_price, MicrogridError::PriceMoved);
            ensure(
                offer.watts.get() >= i128::from(watts),
                MicrogridError::NotEnoughWatts,
            );
            offer.watts.lazy_decrease(i128::from(watts));
            price
        };

        // Each line's flow takes room the way it goes, and gives room the other way.
        let flows = self.flows(from, to, watts);
        let mut market = self.periods.at_mut(&period);
        for (l, &flow) in flows.iter().enumerate() {
            if flow == 0 {
                continue;
            }
            let (forward, backward) = rooms_of(l as u32);
            let (loaded, relieved) = if flow > 0 {
                (forward, backward)
            } else {
                (backward, forward)
            };
            {
                let mut room = market.room.at_mut(loaded);
                ensure(
                    room.get_remaining_capacity() >= flow.abs(),
                    MicrogridError::LineFull,
                );
                room.consume_capacity(flow.abs());
            }
            market.room.at_mut(relieved).consume_capacity(-flow.abs());
        }

        let cost = trade_cost(watts, terms.period_secs, price, terms.tariff, &flows);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        if cost.energy > 0 {
            native.transfer_from(&buyer, seller, cost.energy);
        }
        if cost.network > 0 {
            native.transfer_from(&buyer, &operator, cost.network);
        }
        log_event(&Traded {
            period,
            seller: *seller,
            buyer,
            from,
            to,
            watts: i128::from(watts),
            price,
            energy: cost.energy,
            network: cost.network,
        });
        cost
    }

    /// Delete a period's rooms once it has started, returning their storage. Anyone may.
    ///
    /// The period's trades are in its `Traded` events: the rooms are only needed while trading is
    /// open.
    pub fn close(&mut self, period: u64) {
        let terms = self.load().terms;
        ensure(
            Self::started(&terms, period),
            MicrogridError::PeriodNotStarted,
        );
        ensure(self.opened(period), MicrogridError::PeriodNotOpen);

        let mut market = self.periods.at_mut(&period);
        market.open.delete();
        for line in 0..terms.lines.len() as u32 {
            let (forward, backward) = rooms_of(line);
            market.room.at_mut(forward).delete();
            market.room.at_mut(backward).delete();
        }
    }

    /// Delete `seller`'s offer for `period` once the period has started, returning its storage.
    /// Anyone may.
    pub fn clear(&mut self, seller: &ContractAddress, period: u64) {
        let terms = self.load().terms;
        ensure(
            Self::started(&terms, period),
            MicrogridError::PeriodNotStarted,
        );
        let mut seller_offers = self.offers.at_mut(seller);
        let mut offer = seller_offers.at_mut(&period);
        ensure(
            offer.price.try_get().none_if_missing().is_some(),
            MicrogridError::NoOffer,
        );
        offer.price.delete();
        offer.watts.delete();
    }

    pub fn grid(&self) -> Grid {
        self.load()
    }

    /// Bus `bus`'s shift factors: the share of a watt entering there and leaving at bus 0 that
    /// crosses each line, in units of [`flow::SHIFT_ONE`].
    pub fn shift(&self, bus: u32) -> Column {
        ensure(bus < self.load().terms.buses, MicrogridError::NoSuchBus);
        self.shifts.at(bus).get()
    }

    /// The share of a watt sent from bus `from` to bus `to` that crosses each line, in units of
    /// [`flow::SHIFT_ONE`].
    pub fn factors(&self, from: u32, to: u32) -> VecM<i64, MAX_LINES> {
        let buses = self.load().terms.buses;
        ensure(from < buses && to < buses, MicrogridError::NoSuchBus);
        VecM(flow::transfer(
            &self.shifts.at(from).get(),
            &self.shifts.at(to).get(),
        ))
    }

    /// The bus `meter` is at.
    pub fn meter(&self, meter: &ContractAddress) -> u32 {
        self.bus_of(meter)
    }

    /// `seller`'s offer for `period`, as of this block's start.
    pub fn offer_of(&self, seller: &ContractAddress, period: u64) -> Offer {
        let seller_offers = self.offers.at(seller);
        let offer = seller_offers.at(&period);
        Offer {
            price: offer.price.try_get().none_if_missing().unwrap_or(0),
            watts: offer.watts.get(),
        }
    }

    /// Whether trading for `period` has been opened, and not yet closed.
    pub fn is_open(&self, period: u64) -> bool {
        self.opened(period)
    }

    /// Line `line` in `period`, as of this block's start, in watts. Rounded toward zero.
    pub fn line(&self, period: u64, line: u32) -> LineState {
        let lines = self.load().terms.lines.len() as u32;
        ensure(line < lines, MicrogridError::NoSuchLine);
        ensure(self.opened(period), MicrogridError::PeriodNotOpen);
        let market = self.periods.at(&period);
        let (forward, backward) = rooms_of(line);
        let forward = market.room.at(forward).get_remaining_capacity();
        let backward = market.room.at(backward).get_remaining_capacity();
        // The forward room is the limit less the net flow, and the backward room the limit plus
        // it.
        LineState {
            flow: (backward - forward) / (2 << SHIFT_BITS),
            forward: forward >> SHIFT_BITS,
            backward: backward >> SHIFT_BITS,
        }
    }

    /// What `buyer` would pay `seller` for `watts` in `period`, at the seller's price as of this
    /// block's start. It does not check that the lines or the offer have room.
    pub fn quote(
        &self,
        period: u64,
        seller: &ContractAddress,
        buyer: &ContractAddress,
        watts: u64,
    ) -> Cost {
        let terms = self.load().terms;
        Self::check_watts(watts);
        let price = self.offer_of(seller, period).price;
        ensure(price > 0, MicrogridError::NoOffer);
        let flows = self.flows(self.bus_of(seller), self.bus_of(buyer), watts);
        trade_cost(watts, terms.period_secs, price, terms.tariff, &flows)
    }
}
