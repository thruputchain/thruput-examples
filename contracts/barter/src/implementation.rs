use crate::cycles::{self, MAX_WANTS, NOBODY, Ranking};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::deletable::Deletable;
use thruput_sdk::storage::{Balance, Map, RCQ, Value};
use thruput_sdk::*;

/// The most traders one round can take. It bounds what `trade` reads and holds in memory at once.
pub const MAX_TRADERS: u32 = 256;

/// The traders whose lots a trader wants, best first.
///
/// A fixed-capacity vector rather than an allocating one: `trade` reads one for every trader, and
/// the guest's allocator never frees, so each would otherwise be memory gone for the rest of the
/// call.
pub type Wants = heapless::Vec<ContractAddress, MAX_WANTS>;

/// What a trader brings: an amount of one token, escrowed here until the round is over.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Lot {
    pub token: Address<ERC20Client>,
    pub amount: i128,
}

/// How a round runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terms {
    /// A block whose timepoint is at or after this takes no more lots.
    pub listing_end: TimePoint,

    /// A block whose timepoint is at or after this takes no more rankings, and is the first in
    /// which the round can trade. Rankings open with listing, and run on after it closes, so that
    /// everyone can rank the final table.
    pub ranking_end: TimePoint,

    /// If nobody has traded by this time, nobody can: each trader then takes back their own lot.
    pub trade_by: TimePoint,

    /// How many lots the round takes, at most [`MAX_TRADERS`].
    pub max_traders: u32,

    /// Native tokens a trader pays the organizer to list: the price of taking one of the round's
    /// seats. Not refunded.
    pub listing_fee: i128,

    /// Native tokens a trader deposits to list, and gets back with their claim. It pays for the
    /// storage the trader's entries take while the round runs; see [`bond_needed`].
    pub bond: i128,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    /// Who started the round, and is paid its listing fees. They have no other power over it.
    pub organizer: ContractAddress,
    pub terms: Terms,
}

/// What a trade did.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// How many listed.
    pub traders: u32,

    /// How many of them get someone else's lot. The rest keep their own.
    pub moved: u32,
}

#[contract_exception]
pub enum BarterError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not a round anyone could trade in: see `initialize`.
    InvalidTerms = 3,
    /// The round does not hold the native tokens `initialize` asks for.
    ReserveTooSmall = 4,
    /// Listing has closed.
    ListingClosed = 5,
    /// Every seat in the round is taken.
    RoundFull = 6,
    /// The caller has already listed a lot in this round.
    AlreadyListed = 7,
    /// A lot of nothing, of no token, of this contract, or of the native token, which this
    /// contract also holds to pay for its storage.
    InvalidLot = 8,
    /// Ranking has closed.
    RankingClosed = 9,
    /// The caller has no lot in this round.
    NotListed = 10,
    /// A ranking that names its own trader, or anyone twice.
    InvalidWants = 11,
    /// The round cannot trade before ranking closes.
    RankingOpen = 12,
    /// The round cannot trade at or after `trade_by`.
    TradingClosed = 13,
    AlreadyTraded = 14,
    /// There is nothing to claim until the round trades, or `trade_by` passes without it.
    NotSettled = 15,
    /// The trader has nothing here to claim: they never listed, or they have claimed.
    NothingToClaim = 16,
}

#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Listed {
    #[topic]
    pub trader: ContractAddress,
    #[topic]
    pub token: Address<ERC20Client>,
    pub amount: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Ranked {
    #[topic]
    pub trader: ContractAddress,
    pub wants: Wants,
}

#[derive(Event, Clone, Debug)]
pub struct Traded {
    pub traders: u32,
    pub moved: u32,
}

#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Claimed {
    #[topic]
    pub trader: ContractAddress,
    /// Whose lot it was: the trader's own, if it did not move.
    #[topic]
    pub from: ContractAddress,
    pub lot: Lot,
}

/// How many data items one trader stores: a lot, a ranking, and the record of whose lot they
/// get. See [`bond_needed`].
pub const ITEMS_PER_TRADER: i128 = 3;

/// How many bonds' worth of native tokens a round must hold when it starts.
///
/// The round's own storage is four items (its terms, seats, outcome and queue), each no larger
/// than a full ranking, so each costs at most `bond / ITEMS_PER_TRADER`: under two bonds.
///
/// The rest is room for claims. A claim deletes its trader's entries, but their deposits come back
/// only when it commits, so the bond it refunds comes out of tokens the round already holds. The
/// bonds traders paid are spent on their own entries, so a block's claims refund out of this
/// reserve: about six of them. A claim the reserve cannot cover in its block is refused, and can
/// be sent again in the next, once earlier claims' deposits are back.
pub const RESERVE_BONDS: i128 = 8;

/// The native tokens a round with this bond must hold when it starts. See [`RESERVE_BONDS`].
pub fn reserve_needed(bond: i128) -> i128 {
    bond.saturating_mul(RESERVE_BONDS)
}

/// The bond that pays for one trader's storage: [`ITEMS_PER_TRADER`] items, each priced as the
/// largest of them.
///
/// `item` is the network's price of that largest item, a full ranking: a data item of
/// [`MAX_WANTS`] addresses and a length, 260 bytes.
pub fn bond_needed(item: i128) -> i128 {
    item.saturating_mul(ITEMS_PER_TRADER)
}

/// One round of many-way barter.
///
/// Traders list a lot each, and rank the other lots they would rather have. When ranking closes,
/// anyone calls `trade`, which runs top trading cycles (see [`crate::cycles`]) over the whole
/// table at once: everyone who can be made better off by a cycle of swaps is, nobody is made worse
/// off, and nobody can do better by ranking anything but what they want. Then each trader claims
/// what they got.
///
/// Every step but `trade` writes only its own trader's keys, so listings, rankings and claims from
/// any number of traders do not conflict. `trade` runs once, over at most [`MAX_TRADERS`] traders.
#[thruput_sdk::storage]
pub struct Barter {
    round: Value<Round>,

    // Seats left. Set when the round starts; each listing takes one, with a decrease that merges
    // with the other listings in its block, so a crowd listing at once is admitted up to the
    // number of seats and no further.
    seats: Balance,

    // Who listed, for `trade` to read back. An `RCQ`'s inserts commute, so listings do not
    // conflict over it, as they would over a vector's length.
    traders: RCQ<ContractAddress>,

    // Each trader's lot, from listing until the claim that takes it.
    lots: Map<ContractAddress, Value<Lot>>,

    // Each trader's ranking, from their last `rank` until their claim.
    wants: Map<ContractAddress, Value<Wants>>,

    // After the trade: whose lot each trader gets, their own if it did not move. Written for every
    // trader, so that a trader without one has claimed (or never listed): a missing record never
    // stands for "their own lot", which may be on its way to someone else.
    gets: Map<ContractAddress, Value<ContractAddress>>,

    outcome: Value<Outcome>,
}

impl Barter {
    fn round_or_throw(&self) -> Round {
        self.round
            .try_get()
            .none_if_missing()
            .or_throw(BarterError::NotInitialized)
    }

    fn valid_terms(terms: &Terms) -> bool {
        get_block_timepoint() < terms.listing_end
            && terms.listing_end <= terms.ranking_end
            && terms.ranking_end < terms.trade_by
            && (2..=MAX_TRADERS).contains(&terms.max_traders)
            && terms.listing_fee >= 0
            && terms.bond >= 0
    }

    fn outcome_if_traded(&self) -> Option<Outcome> {
        self.outcome.try_get().none_if_missing()
    }

    // Everyone who listed, sorted, so that a ranking's addresses can be found by binary search.
    // Drains the queue. One allocation, sized from the seats taken.
    fn drain_traders(&mut self, max_traders: u32) -> Vec<ContractAddress> {
        let listed = i128::from(max_traders) - self.seats.get();
        let mut traders = Vec::with_capacity(listed as usize);
        while let Some(trader) = self.traders.try_consume().none_if_missing() {
            traders.push(trader);
        }
        traders.sort_unstable();
        traders
    }

    // Each trader's ranking, by index into `traders`. A name that did not list is passed over:
    // there is no lot of theirs to want.
    fn read_rankings(&self, traders: &[ContractAddress]) -> Vec<Ranking> {
        let mut rankings = Vec::with_capacity(traders.len());
        for trader in traders {
            let mut ranking = [NOBODY; MAX_WANTS];
            if let Some(wants) = self.wants.at(trader).try_get().none_if_missing() {
                let found = wants
                    .iter()
                    .filter_map(|wanted| traders.binary_search(wanted).ok());
                for (place, index) in ranking.iter_mut().zip(found) {
                    *place = index as u16;
                }
            }
            rankings.push(ranking);
        }
        rankings
    }
}

#[contract(
    throws(BarterError, thruput_erc20_if::ERC20Error),
    emits(Listed, Ranked, Traded, Claimed)
)]
impl Barter {
    /// Start a round: the caller is its organizer. Call it in the transaction that deploys the
    /// contract.
    ///
    /// Listing must close in the future, ranking no earlier than listing, and trading after
    /// ranking. A round takes 2 to [`MAX_TRADERS`] traders, and its fee and bond are not negative.
    /// The contract must already hold the native tokens [`reserve_needed`] asks for: send them to
    /// its address before deploying it, or earlier in the same transaction.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.round.try_get().none_if_missing().is_none(),
            BarterError::AlreadyInitialized,
        );
        ensure(Self::valid_terms(&terms), BarterError::InvalidTerms);
        ensure(
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&get_current_address())
                >= reserve_needed(terms.bond),
            BarterError::ReserveTooSmall,
        );

        self.round.set_exclusive(&Round {
            organizer: get_caller(),
            terms,
        });
        self.seats.increase(i128::from(terms.max_traders));
    }

    /// List `lot`, escrowing it here on an allowance the caller grants this contract. Also takes
    /// the listing fee, for the organizer, and the bond, both in native tokens on an allowance of
    /// those. One lot per trader.
    ///
    /// Two listings from one trader in one block cannot both commit, and a listing that finds the
    /// round full is refused. When more listings arrive in one block than there are seats left,
    /// the round takes as many as it has seats for, and the rest fail at commit.
    pub fn list(&mut self, lot: Lot) {
        let Round { organizer, terms } = self.round_or_throw();
        ensure(
            get_block_timepoint() < terms.listing_end,
            BarterError::ListingClosed,
        );
        let here = get_current_address();
        ensure(
            lot.amount > 0
                && lot.token != ContractAddress::default()
                && lot.token != here
                && lot.token != ADDRESS_NATIVE_TOKEN,
            BarterError::InvalidLot,
        );
        let trader = get_caller();
        ensure(
            self.lots.at(&trader).try_get().none_if_missing().is_none(),
            BarterError::AlreadyListed,
        );
        ensure(self.seats.get() > 0, BarterError::RoundFull);

        // A seat. The decrease merges with the block's other listings, and the runtime admits
        // them while the seats last.
        self.seats.decrease(1);
        // Exclusive, so that a trader's second listing in this block, which also found no lot,
        // conflicts with this one instead of escrowing a second lot under the same key.
        self.lots.at_mut(&trader).set_exclusive(&lot);
        self.traders.insert(&trader);

        lot.token.client().transfer_from(&trader, &here, lot.amount);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        if terms.listing_fee > 0 {
            native.transfer_from(&trader, &organizer, terms.listing_fee);
        }
        if terms.bond > 0 {
            native.transfer_from(&trader, &here, terms.bond);
        }

        log_event(&Listed {
            trader,
            token: lot.token,
            amount: lot.amount,
        });
    }

    /// Rank the lots the caller would rather have than their own, best first, by their traders'
    /// addresses. Replaces the caller's last ranking. Anything not ranked is worse than the
    /// caller's own lot, so an empty ranking keeps it.
    ///
    /// Rankings are public, and may name traders who have not listed yet. A name that never
    /// lists is passed over when the round trades.
    pub fn rank(&mut self, wants: Wants) {
        let Round { terms, .. } = self.round_or_throw();
        ensure(
            get_block_timepoint() < terms.ranking_end,
            BarterError::RankingClosed,
        );
        let trader = get_caller();
        ensure(
            self.lots.at(&trader).try_get().none_if_missing().is_some(),
            BarterError::NotListed,
        );
        for (place, wanted) in wants.iter().enumerate() {
            ensure(
                *wanted != trader && !wants[..place].contains(wanted),
                BarterError::InvalidWants,
            );
        }

        self.wants.at_mut(&trader).set(&wants);
        log_event(&Ranked { trader, wants });
    }

    /// Trade: find who gets whose lot, from every lot and ranking, all at once. Anyone may call
    /// it, once, from the block in which ranking closes until `trade_by`.
    ///
    /// The outcome is a pure function of the lots and the rankings, which nobody can change by
    /// then, so it does not matter who trades, or when.
    pub fn trade(&mut self) -> Outcome {
        let Round { terms, .. } = self.round_or_throw();
        let now = get_block_timepoint();
        ensure(now >= terms.ranking_end, BarterError::RankingOpen);
        ensure(now < terms.trade_by, BarterError::TradingClosed);
        ensure(
            self.outcome_if_traded().is_none(),
            BarterError::AlreadyTraded,
        );

        let traders = self.drain_traders(terms.max_traders);
        let rankings = self.read_rankings(&traders);
        let gets = cycles::top_trading_cycles(&rankings);

        let mut moved = 0;
        for (trader, &from_index) in traders.iter().zip(&gets) {
            let from = &traders[from_index as usize];
            self.gets.at_mut(trader).set(from);
            if from != trader {
                moved += 1;
            }
        }

        let outcome = Outcome {
            traders: traders.len() as u32,
            moved,
        };
        // Exclusive, so that two trades in one block cannot both commit.
        self.outcome.set_exclusive(&outcome);
        log_event(&Traded {
            traders: outcome.traders,
            moved,
        });
        outcome
    }

    /// Deliver to `trader` the lot they got, and return their bond. Anyone may claim for anyone,
    /// since the tokens only ever go to the trader.
    ///
    /// Once the round has traded, that is whoever's lot the trade gave them, or their own. If
    /// `trade_by` passes without a trade, it is their own.
    pub fn claim(&mut self, trader: &ContractAddress) -> Lot {
        let Round { terms, .. } = self.round_or_throw();

        // An exclusive delete is what makes a claim happen once: two claims for one trader in one
        // block both find what they delete, but the second conflicts and cannot commit, and in any
        // later block it is gone. (A plain delete would not do: two deletes of one key do not
        // conflict.) What is deleted is whatever entitles this trader, and nobody else, to a lot.
        let (from, lot) = match self.outcome_if_traded() {
            // After the trade, the trader's record of whose lot they get. Only claims for this
            // trader read it, and no other record names the same lot, so the lot needs no lock of
            // its own.
            Some(_) => {
                let mut record = self.gets.at_mut(trader);
                let from = record
                    .try_get()
                    .none_if_missing()
                    .or_throw(BarterError::NothingToClaim);
                record.delete_exclusive();
                let mut entry = self.lots.at_mut(&from);
                let lot = entry.get();
                entry.delete();
                (from, lot)
            }
            // Without a trade, the trader's own lot, which nobody else can claim.
            None => {
                ensure(
                    get_block_timepoint() >= terms.trade_by,
                    BarterError::NotSettled,
                );
                let mut entry = self.lots.at_mut(trader);
                let lot = entry
                    .try_get()
                    .none_if_missing()
                    .or_throw(BarterError::NothingToClaim);
                entry.delete_exclusive();
                (*trader, lot)
            }
        };
        self.wants.at_mut(trader).delete();

        lot.token.client().transfer(trader, lot.amount);
        if terms.bond > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(trader, terms.bond);
        }

        log_event(&Claimed {
            trader: *trader,
            from,
            lot,
        });
        lot
    }

    /// The round's organizer and terms.
    pub fn round(&self) -> Round {
        self.round_or_throw()
    }

    /// Seats still open.
    pub fn seats_left(&self) -> u32 {
        self.seats.get() as u32
    }

    /// `trader`'s lot, until it is claimed.
    pub fn lot_of(&self, trader: &ContractAddress) -> Option<Lot> {
        self.lots.at(trader).try_get().none_if_missing()
    }

    /// `trader`'s ranking, until they claim. Empty if they have not ranked.
    pub fn wants_of(&self, trader: &ContractAddress) -> Wants {
        self.wants
            .at(trader)
            .try_get()
            .none_if_missing()
            .unwrap_or_default()
    }

    /// Once the round has traded: whose lot `trader` gets, their own if it did not move, until
    /// they claim it.
    pub fn receives(&self, trader: &ContractAddress) -> Option<ContractAddress> {
        self.gets.at(trader).try_get().none_if_missing()
    }

    /// What the trade did, once it has happened.
    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome_if_traded()
    }
}
