use crate::split::share;
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::storage::{Balance, Map, Node, Value, deletable::Deletable};
use thruput_sdk::time::period_at;
use thruput_sdk::*;

/// The most artists one listener can play in one period.
///
/// It bounds what settling a listener costs: one credit per artist. It also keeps a ledger under
/// the chain's 1 KiB limit on a stored value: a full one encodes in 795 bytes.
pub const MAX_ARTISTS: u32 = 24;

#[contract_exception]
pub enum JukeboxError {
    /// `initialize` was called on a jukebox that is already running.
    AlreadyInitialized = 1,
    /// The jukebox has not been initialized.
    NotInitialized = 2,
    /// The fee, the period or the play limit is zero.
    InvalidConfig = 3,
    /// The first period has not started.
    NotOpen = 4,
    /// The caller has already paid for this period.
    AlreadySubscribed = 5,
    /// The caller has not paid for this period.
    NotSubscribed = 6,
    /// The caller asked to record zero plays.
    ZeroPlays = 7,
    /// The listener has played as many songs as one period allows.
    TooManyPlays = 8,
    /// The listener has played `MAX_ARTISTS` artists this period, and this is a new one.
    TooManyArtists = 9,
    /// The listener has no ledger to settle.
    NothingToSettle = 10,
    /// The listener's period has not ended.
    PeriodNotOver = 11,
}

/// A jukebox's terms, fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// The token fees are paid in.
    pub token: Address<ERC20Client>,
    /// What a listener pays for one period.
    pub fee: u64,
    /// When the first period starts.
    pub origin: TimePoint,
    /// How long a period lasts: a month, say.
    pub period: TimeSpan,
    /// The most songs one listener can play in one period: a month of songs back to back, say.
    pub max_plays: u32,
}

/// How many songs a listener played by one artist.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plays {
    pub artist: ContractAddress,
    pub count: u32,
}

/// What a listener played in the one period they paid for.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ledger {
    /// The period the listener paid for.
    pub period: u64,
    /// Every song they played in it.
    pub total_plays: u32,
    /// The artists they played, in the order they first played them.
    pub artists: VecM<Plays, MAX_ARTISTS>,
}

/// One artist's plays and earnings for a period, under both splits.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally {
    /// Songs of theirs played in the period, by every listener.
    pub plays: u128,
    /// What settled listeners have paid them for the period.
    pub paid: u128,
    /// What they would be paid if the period's fees were pooled and split by plays, as most
    /// streaming services do.
    pub pro_rata: u128,
}

#[derive(Event)]
pub struct Subscribed<'a> {
    #[topic]
    pub listener: &'a ContractAddress,
    pub period: u64,
}

#[derive(Event)]
pub struct Settled<'a> {
    #[topic]
    pub listener: &'a ContractAddress,
    pub period: u64,
    /// The songs the fee was split over. Zero means the fee went back to the listener.
    pub plays: u32,
}

/// A period's totals across every listener. Only `tally` reads them: no payment depends on them.
#[derive(Storage)]
struct PeriodTotals {
    fees: Balance,
    plays: Balance,
    artist_plays: Map<ContractAddress, Balance>,
    artist_paid: Map<ContractAddress, Balance>,
}

/// A music subscription that pays each listener's fee to the artists that listener played.
///
/// A listener pays a flat fee for a period and plays songs. When the period is over, their fee is
/// split among the artists they played, in proportion to their plays: the listener's own money
/// follows the listener's own ears. A listener who played nothing gets their fee back.
///
/// Fake plays therefore spend only the faker's own money. An artist who pays for ten accounts and
/// plays their own songs all month gets back exactly the ten fees. Under the pooled ("pro-rata")
/// split that most streaming services use, the same plays would take a share of everyone's fees;
/// [`tally`](Self::tally) shows both.
///
/// What may share a block:
///
/// - Listeners never conflict with each other. Each has one ledger, and the totals they add to
///   are `Balance`s that only take merging increases.
/// - Settlements credit artists with merging increases, so a hundred listeners can pay the same
///   artist in one block, beside that artist's withdrawal.
/// - A listener's ledger is written exclusively: their own subscribes, plays and settlements go
///   one a block.
#[storage]
pub struct Jukebox {
    config: Value<Config>,
    /// Each listener's ledger for the last period they paid for, until it is settled.
    ledgers: Map<ContractAddress, Value<Ledger>>,
    /// What each artist can withdraw.
    earnings: Map<ContractAddress, Balance>,
    /// Each period's totals across every listener, read only by `tally`.
    totals: Map<u64, Node<PeriodTotals>>,
}

#[contract(throws(JukeboxError, ERC20Error), emits(Subscribed, Settled))]
impl Jukebox {
    /// Start the jukebox. Callable once.
    pub fn initialize(&mut self, config: Config) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            JukeboxError::AlreadyInitialized,
        );
        ensure(
            config.fee > 0 && config.period > TimeSpan::ZERO && config.max_plays > 0,
            JukeboxError::InvalidConfig,
        );
        self.config.set_exclusive(&config);
    }

    /// Pay the fee for the current period, and settle the listener's last period if it is still
    /// open. Returns the period paid for.
    ///
    /// The fee is taken on an allowance the caller grants this contract.
    pub fn subscribe(&mut self) -> u64 {
        let config = self.config_or_throw();
        let period = Self::current_period(&config);
        let listener = get_caller();
        if let Some(last) = self.ledger(listener) {
            ensure(last.period < period, JukeboxError::AlreadySubscribed);
            self.pay_out(&config, &listener, &last);
        }

        config.token.client().transfer_from(
            &listener,
            &get_current_address(),
            i128::from(config.fee),
        );
        // Exclusive: two subscriptions in one block would both write this same empty ledger, and
        // identical writes merge. Both fees would be taken, and one of them never paid out.
        self.ledgers.at_mut(&listener).set_exclusive(&Ledger {
            period,
            total_plays: 0,
            artists: VecM::default(),
        });
        self.totals
            .at_mut(&period)
            .fees
            .lazy_increase(i128::from(config.fee));
        log_event(&Subscribed {
            listener: &listener,
            period,
        });
        period
    }

    /// Record that the caller played `count` songs by `artist` in the current period.
    pub fn play(&mut self, artist: ContractAddress, count: u32) {
        ensure(count > 0, JukeboxError::ZeroPlays);
        let config = self.config_or_throw();
        let period = Self::current_period(&config);
        let listener = get_caller();
        let mut ledger = self
            .ledger(listener)
            .filter(|ledger| ledger.period == period)
            .or_throw(JukeboxError::NotSubscribed);

        ledger.total_plays = ledger
            .total_plays
            .checked_add(count)
            .filter(|&total| total <= config.max_plays)
            .or_throw(JukeboxError::TooManyPlays);
        let entries = &mut ledger.artists.0;
        match entries.iter_mut().find(|plays| plays.artist == artist) {
            // Below `total_plays`, which is at most `max_plays`.
            Some(plays) => plays.count += count,
            None => {
                ensure(
                    entries.len() < VecM::<Plays, MAX_ARTISTS>::MAX_LEN,
                    JukeboxError::TooManyArtists,
                );
                entries.push(Plays { artist, count });
            }
        }
        // Exclusive: two identical plays in one block would write identical ledgers, which merge,
        // and count once here but twice in the totals below.
        self.ledgers.at_mut(&listener).set_exclusive(&ledger);

        let mut totals = self.totals.at_mut(&period);
        totals.plays.lazy_increase(i128::from(count));
        totals
            .artist_plays
            .at_mut(&artist)
            .lazy_increase(i128::from(count));
    }

    /// Pay out `listener`'s ledger, once its period is over. Anyone may call it: the artists in
    /// it are owed. A listener who renews settles their own, in `subscribe`.
    pub fn settle(&mut self, listener: ContractAddress) {
        let config = self.config_or_throw();
        let ledger = self
            .ledger(listener)
            .or_throw(JukeboxError::NothingToSettle);
        ensure(
            ledger.period < Self::current_period(&config),
            JukeboxError::PeriodNotOver,
        );
        // Exclusive: two settlements in one block would both delete the ledger, deletes merge,
        // and both would credit its artists.
        self.ledgers.at_mut(&listener).delete_exclusive();
        self.pay_out(&config, &listener, &ledger);
    }

    /// Pay the caller everything they have earned. Returns the amount.
    ///
    /// Credits from settlements in the same block merge with it. Two withdrawals in one block
    /// would take the same earnings twice; the runtime commits only one.
    pub fn withdraw(&mut self) -> u128 {
        let config = self.config_or_throw();
        let artist = get_caller();
        let earned = self.earnings.at(&artist).get();
        if earned > 0 {
            self.earnings.at_mut(&artist).decrease(earned);
            config.token.client().transfer(&artist, earned);
        }
        earned.unsigned_abs()
    }

    /// The jukebox's terms.
    pub fn config(&self) -> Config {
        self.config_or_throw()
    }

    /// The period now.
    pub fn period_index(&self) -> u64 {
        Self::current_period(&self.config_or_throw())
    }

    /// `listener`'s unsettled ledger, if any.
    pub fn ledger(&self, listener: ContractAddress) -> Option<Ledger> {
        self.ledgers.at(&listener).try_get().none_if_missing()
    }

    /// What `artist` can withdraw.
    pub fn earnings(&self, artist: ContractAddress) -> u128 {
        self.earnings.at(&artist).get().unsigned_abs()
    }

    /// `artist`'s `period`: plays, what settled listeners have paid, and what a pooled split would
    /// have paid.
    pub fn tally(&self, period: u64, artist: ContractAddress) -> Tally {
        let totals = self.totals.at(&period);
        let as_u128 = |balance: &Balance| balance.get().unsigned_abs();
        let (fees, all_plays) = (as_u128(&totals.fees), as_u128(&totals.plays));
        let plays = as_u128(&totals.artist_plays.at(&artist));
        Tally {
            plays,
            paid: as_u128(&totals.artist_paid.at(&artist)),
            // At most `fees`, since `plays ≤ all_plays`; nothing when nobody has played.
            pro_rata: checked_mul_div_u128(fees, plays, all_plays).unwrap_or(0),
        }
    }
}

impl Jukebox {
    // The jukebox's terms, or `NotInitialized` if it has none.
    fn config_or_throw(&self) -> Config {
        self.config
            .try_get()
            .none_if_missing()
            .or_throw(JukeboxError::NotInitialized)
    }

    // The period the block falls in. Every transaction in a block computes the same one.
    fn current_period(config: &Config) -> u64 {
        period_at(config.origin, config.period, get_block_timepoint())
            .or_throw(JukeboxError::NotOpen)
            .index
    }

    // Split the ledger's fee among its artists, or return it to a listener who played nothing.
    // The caller removes or replaces the ledger.
    fn pay_out(&mut self, config: &Config, listener: &ContractAddress, ledger: &Ledger) {
        if ledger.total_plays == 0 {
            config
                .token
                .client()
                .transfer(listener, i128::from(config.fee));
        } else {
            let mut before = 0;
            for plays in ledger.artists.iter() {
                // The counts add up to `total_plays`.
                let after = before + plays.count;
                let part = i128::from(share(config.fee, before, after, ledger.total_plays));
                self.earnings.at_mut(&plays.artist).lazy_increase(part);
                self.totals
                    .at_mut(&ledger.period)
                    .artist_paid
                    .at_mut(&plays.artist)
                    .lazy_increase(part);
                before = after;
            }
        }
        log_event(&Settled {
            listener,
            period: ledger.period,
            plays: ledger.total_plays,
        });
    }
}
