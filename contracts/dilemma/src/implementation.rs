use crate::game::{self, MAX_SEATS, Machine};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Balance, CapacityConstraint, RCQ, Value};
use thruput_sdk::*;

/// Gas to give `settle`: about twice what the costliest settlement the terms allow takes in the
/// RV32 guest, 270 million for 64 entries, 1,000 rounds with noise, and 1,000 generations, and
/// within the billion a transaction may use. Most tournaments take far less: eight entries take
/// under 2 million. See `tests/test_rv32.rs`.
pub const SETTLE_GAS: u64 = 600_000_000;

/// The items an entry stores, all paid for when it enters: its ticket in the queue, the ticket
/// again once `seal` numbers it, its machine, and its standing.
pub const ITEMS_PER_ENTRY: i128 = 4;

/// The most bytes an item an entry stores can hold: a ticket, which is two 32-byte hashes.
pub const MAX_ITEM_BYTES: u32 = 64;

/// The item fee that pays for the largest item an entry stores, at the network's prices: one data
/// item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// How a tournament runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token entry fees and prizes are paid in. Not the native token, which pays for storage.
    pub currency: Address<ERC20Client>,

    /// What an entry pays into the pool. More than nothing.
    pub entry_fee: i128,

    /// Native tokens an entry pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,

    /// Who gets the pool if nobody reveals a machine.
    pub organizer: ContractAddress,

    /// How many entries the tournament takes: 1 to [`MAX_SEATS`].
    pub seats: u32,

    /// The rounds of each match: 1 to [`game::MAX_ROUNDS`]. A machine of [`game::STATES`] states
    /// counts at most that many rounds, so in a longer match no machine knows which round is the
    /// last, and none can defect on it because it is.
    pub rounds: u32,

    /// The chance that a move slips to the other move, in basis points: 0 to
    /// [`game::NOISE_SCALE`].
    pub noise: u32,

    /// The generations of the ecology, which decides the payouts: 0 to
    /// [`game::MAX_GENERATIONS`]. With 0, the pool is shared equally among the revealed entries.
    pub generations: u32,

    /// The first block time that takes no more entries.
    pub entries_close: TimePoint,

    /// The first block time that takes no more reveals. After `entries_close`.
    pub reveals_close: TimePoint,
}

/// An entry: who entered, and the machine they committed to.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Ticket {
    pub entrant: ContractAddress,
    /// See [`commitment`].
    pub commitment: SHA256Hash,
}

/// How a revealed entry did.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Standing {
    /// What it scored in all its matches, its twin's among them: Axelrod's ranking.
    pub score: u32,
    /// Its population after the last generation, out of [`game::POPULATION`].
    pub share: u32,
    /// What it was paid.
    pub paid: i128,
}

/// How a tournament ended.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Outcome {
    /// The entries that revealed their machines, and played.
    pub revealed: u32,
    /// The revealed entries whose population did not die out.
    pub survivors: u32,
    /// The entry with the largest population at the end, the lowest index among equals.
    pub winner: Option<u32>,
    /// The seed of the matches' noise: see [`seed`].
    pub seed: SHA256Hash,
    /// What the pool held, all of which was paid out.
    pub pool: i128,
}

#[contract_exception]
pub enum DilemmaError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a tournament can run on: see `initialize`.
    InvalidTerms = 3,
    EntriesClosed = 4,
    /// Every seat is taken.
    Full = 5,
    EntriesOpen = 6,
    AlreadySealed = 7,
    /// Nobody has numbered the entries yet: see `seal`.
    NotSealed = 8,
    RevealsClosed = 9,
    RevealsOpen = 10,
    NoSuchEntry = 11,
    /// Only an entry's entrant reveals it.
    NotYourEntry = 12,
    AlreadyRevealed = 13,
    /// The machine and salt are not the ones the entry committed to.
    WrongReveal = 14,
    /// A transition of the machine names no state.
    InvalidMachine = 15,
    /// A prize must be for more than nothing.
    InvalidAmount = 16,
    AlreadySettled = 17,
}

#[derive(Event, Clone, Debug)]
pub struct Entered {
    #[topic]
    pub entrant: ContractAddress,
    pub commitment: SHA256Hash,
}

#[derive(Event, Clone, Debug)]
pub struct Funded {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// The entries were numbered, in the queue's order.
#[derive(Event, Clone, Debug)]
pub struct Sealed {
    pub entries: u32,
}

// The events below spell out the types they report, which derive `Debug` only off the guest.

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub entrant: ContractAddress,
    pub index: u32,
    /// The machine's [`Machine::to_bytes`].
    pub machine: [u8; game::MACHINE_BYTES],
}

/// A revealed entry's [`Standing`].
#[derive(Event, Clone, Debug)]
pub struct Paid {
    #[topic]
    pub entrant: ContractAddress,
    pub index: u32,
    pub score: u32,
    pub share: u32,
    pub paid: i128,
}

/// The tournament's [`Outcome`].
#[derive(Event, Clone, Debug)]
pub struct Settled {
    pub revealed: u32,
    pub survivors: u32,
    pub winner: Option<u32>,
    pub seed: SHA256Hash,
    pub pool: i128,
}

/// Tags a commitment as one to an entry in a tournament of this contract.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/dilemma/commitment";

/// Tags the seed of a tournament's noise.
pub const SEED_DOMAIN: &[u8] = b"thruput-examples/dilemma/seed";

/// What an entrant commits to: the SHA-256 of [`COMMITMENT_DOMAIN`], the tournament's address,
/// the entrant's address and the salt, 32 bytes each, then the machine's [`Machine::to_bytes`].
///
/// The commitment names the entrant, so nobody else can reveal it, and the salt keeps a machine
/// from being found by trying them all against it.
pub fn commitment(
    tournament: &ContractAddress,
    entrant: &ContractAddress,
    machine: &Machine,
    salt: &SHA256Hash,
) -> SHA256Hash {
    let mut bytes = [0u8; COMMITMENT_DOMAIN.len() + 3 * 32 + game::MACHINE_BYTES];
    let fields: [&[u8]; 5] = [
        COMMITMENT_DOMAIN,
        tournament.as_ref(),
        entrant.as_ref(),
        &**salt,
        &machine.to_bytes(),
    ];
    let mut at = 0;
    for field in fields {
        bytes[at..at + field.len()].copy_from_slice(field);
        at += field.len();
    }
    sha256(&bytes)
}

/// The seed of a tournament's noise: the SHA-256 of [`SEED_DOMAIN`] and the tournament's address,
/// then each revealed entry's index, 4 bytes big-endian, and its machine's [`Machine::to_bytes`],
/// in entry order. Nobody knows it until the last reveal. The matches read its first 8 bytes,
/// big-endian.
pub fn seed(tournament: &ContractAddress, indices: &[u32], machines: &[Machine]) -> SHA256Hash {
    let mut hasher = Hasher::new();
    hasher.update(&SEED_DOMAIN);
    hasher.update(tournament);
    for (index, machine) in indices.iter().zip(machines) {
        hasher.update(&index.to_be_bytes());
        hasher.update(&machine.to_bytes());
    }
    hasher.finish()
}

/// A round-robin tournament of the iterated prisoner's dilemma, and its ecology, run by the
/// chain.
///
/// Entrants commit to machines while entries are open, paying an entry fee into the pool. Then
/// anyone numbers the entries, and each entrant reveals their machine. Once reveals close, one
/// call plays every revealed machine against every other, and against its twin, and runs the
/// ecology: generations in which each machine's population grows with what it scores against the
/// population. The pool is paid out in proportion to the populations at the end.
#[thruput_sdk::storage]
pub struct Dilemma {
    terms: Value<Terms>,
    // The seats left. An entry takes one, and the runtime admits a block's entries while they fit.
    seats: CapacityConstraint,
    // The entries, until `seal` numbers them in the order the queue gives them. Any number of
    // entries in one block insert into it, and none reads it.
    tickets: RCQ<Ticket>,
    // The entry fees and prizes. Additions merge.
    pool: Balance,
    // How many entries `seal` numbered.
    field: Value<u32>,
    entries: Array<Value<Ticket>, MAX_SEATS>,
    machines: Array<Value<Machine>, MAX_SEATS>,
    standings: Array<Value<Standing>, MAX_SEATS>,
    outcome: Value<Outcome>,
}

// The revealed entries, and how they did: what `settle` pays out from.
struct Played {
    // The revealed entries' indices, in entry order. The first `revealed` count.
    indices: [u32; MAX_SEATS],
    revealed: usize,
    seed: SHA256Hash,
    // In the order of `indices`.
    results: game::Results,
}

// A machine to fill an array with before the revealed ones are read in.
const NO_MACHINE: Machine = Machine {
    moves: [0; game::STATES],
    on_cooperate: [0; game::STATES],
    on_defect: [0; game::STATES],
};

impl Dilemma {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(DilemmaError::NotInitialized)
    }

    fn is_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && terms.organizer != ContractAddress::default()
            && terms.entry_fee > 0
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(ITEMS_PER_ENTRY).is_some()
            && (1..=MAX_SEATS as u32).contains(&terms.seats)
            && (1..=game::MAX_ROUNDS).contains(&terms.rounds)
            && terms.noise <= game::NOISE_SCALE
            && terms.generations <= game::MAX_GENERATIONS
            && get_block_timepoint() < terms.entries_close
            && terms.entries_close < terms.reveals_close
    }

    // Read the revealed entries, in entry order, and play them. If nobody sealed, nobody
    // revealed.
    //
    // Never inlined, so that the machines live only in this call, and `settle` holds neither them
    // nor the scores while it reads and writes storage.
    #[inline(never)]
    fn play(&self, terms: &Terms) -> Played {
        let mut indices = [0; MAX_SEATS];
        let mut machines = [NO_MACHINE; MAX_SEATS];
        let mut n = 0;
        for index in 0..self.field().unwrap_or(0) {
            if let Some(machine) = self.machine(index) {
                (indices[n], machines[n]) = (index, machine);
                n += 1;
            }
        }
        let seed = seed(&get_current_address(), &indices[..n], &machines[..n]);
        let mut first_eight = [0; 8];
        first_eight.copy_from_slice(&seed[..8]);
        let results = game::tournament(
            &machines[..n],
            terms.rounds,
            terms.noise,
            u64::from_be_bytes(first_eight),
            terms.generations,
        );
        Played {
            indices,
            revealed: n,
            seed,
            results,
        }
    }

    // Take the item fee for `items` items from `payer`, in native tokens, on an allowance.
    fn charge(terms: &Terms, payer: &ContractAddress, items: i128) {
        // `initialize` checked that this fits.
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
    throws(DilemmaError, thruput_erc20_if::ERC20Error),
    emits(Entered, Funded, Sealed, Revealed, Paid, Settled)
)]
impl Dilemma {
    /// Start the tournament. Call it in the transaction that deploys the contract.
    ///
    /// The currency is a token other than this contract and the native token, the entry fee is
    /// more than nothing, the item fee is not negative, the seats, rounds, noise and generations
    /// are within their limits, and entries close in the future and before reveals do. On a
    /// network that prices storage, send the contract's address the native tokens for its own
    /// items before deploying it: its terms, seats, queue, pool, field and outcome. Each entry pays
    /// for its own.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            DilemmaError::AlreadyInitialized,
        );
        ensure(Self::is_valid(&terms), DilemmaError::InvalidTerms);
        self.terms.set_exclusive(&terms);
        self.seats.set_capacity(i128::from(terms.seats));
    }

    /// Enter the machine `commitment` commits to: see [`commitment`]. Takes a seat, and the entry
    /// fee, in the currency, on an allowance.
    ///
    /// The caller also pays the item fee for [`ITEMS_PER_ENTRY`] items, in native tokens on an
    /// allowance.
    pub fn enter(&mut self, commitment: SHA256Hash) {
        let terms = self.load();
        ensure(
            get_block_timepoint() < terms.entries_close,
            DilemmaError::EntriesClosed,
        );
        // The seats left as this block began, less any this transaction took. Entries in this
        // block that each find a seat may still be too many: the runtime admits them while they
        // fit, and refuses the rest.
        ensure(self.seats.get_remaining_capacity() >= 1, DilemmaError::Full);
        self.seats.consume_capacity(1);

        let entrant = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&entrant, &get_current_address(), terms.entry_fee);
        self.pool.lazy_increase(terms.entry_fee);
        Self::charge(&terms, &entrant, ITEMS_PER_ENTRY);
        self.tickets.insert(&Ticket {
            entrant,
            commitment,
        });
        log_event(&Entered {
            entrant,
            commitment,
        });
    }

    /// Add `amount` of the currency, on an allowance, to the prize. Anyone may, until reveals
    /// close. Nobody takes a prize back.
    pub fn fund(&mut self, amount: i128) {
        let terms = self.load();
        ensure(
            get_block_timepoint() < terms.reveals_close,
            DilemmaError::RevealsClosed,
        );
        ensure(amount > 0, DilemmaError::InvalidAmount);
        let funder = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&funder, &get_current_address(), amount);
        self.pool.lazy_increase(amount);
        log_event(&Funded { funder, amount });
    }

    /// Number the entries 0, 1, 2 and so on, in the order the queue gives them: block by block,
    /// and within a block in the runtime's order. Anyone may, once entries close and before
    /// reveals do. Returns how many there are. Reveals start in the next block.
    pub fn seal(&mut self) -> u32 {
        let terms = self.load();
        let now = get_block_timepoint();
        ensure(now >= terms.entries_close, DilemmaError::EntriesOpen);
        ensure(now < terms.reveals_close, DilemmaError::RevealsClosed);
        ensure(self.field().is_none(), DilemmaError::AlreadySealed);

        // The seats keep the queue to at most `MAX_SEATS` tickets.
        let mut entries = 0;
        while let Some(ticket) = self.tickets.try_consume().none_if_missing() {
            self.entries.at_mut(entries).set(&ticket);
            entries += 1;
        }
        // Exclusive, so that of two seals in one block, one lands. Only one transaction a block
        // may consume from the queue anyway.
        self.field.set_exclusive(&entries);
        log_event(&Sealed { entries });
        entries
    }

    /// Reveal the machine entry `index` committed to, with the salt. Only the entry's entrant
    /// may, once the entries are numbered and until reveals close.
    pub fn reveal(&mut self, index: u32, machine: Machine, salt: SHA256Hash) {
        let terms = self.load();
        ensure(
            get_block_timepoint() < terms.reveals_close,
            DilemmaError::RevealsClosed,
        );
        let field = self.field().or_throw(DilemmaError::NotSealed);
        ensure(index < field, DilemmaError::NoSuchEntry);
        let ticket = self.entries.at(index).get();
        let entrant = get_caller();
        ensure(ticket.entrant == entrant, DilemmaError::NotYourEntry);
        ensure(self.machine(index).is_none(), DilemmaError::AlreadyRevealed);
        ensure(machine.is_valid(), DilemmaError::InvalidMachine);
        ensure(
            commitment(&get_current_address(), &entrant, &machine, &salt) == ticket.commitment,
            DilemmaError::WrongReveal,
        );
        self.machines.at_mut(index).set(&machine);
        log_event(&Revealed {
            entrant,
            index,
            machine: machine.to_bytes(),
        });
    }

    /// Play the tournament, run its ecology, and pay out the pool. Anyone may, once reveals close.
    ///
    /// Every revealed machine plays every other, and its twin, a match. Then the ecology runs from
    /// equal populations, and each revealed entry is paid the pool in proportion to its
    /// population at the end, rounded down. What rounding leaves goes to the winner. An entry that
    /// did not reveal is paid nothing. If no entry revealed, the organizer gets the pool.
    ///
    /// Give it [`SETTLE_GAS`].
    pub fn settle(&mut self) -> Outcome {
        let terms = self.load();
        ensure(
            get_block_timepoint() >= terms.reveals_close,
            DilemmaError::RevealsOpen,
        );
        ensure(self.outcome().is_none(), DilemmaError::AlreadySettled);

        let played = self.play(&terms);
        let n = played.revealed;
        let (indices, shares) = (&played.indices[..n], &played.results.shares[..n]);

        let pool = self.pool.get();
        let parts = game::split(pool, shares);
        let currency = terms.currency.client();
        for (k, &index) in indices.iter().enumerate() {
            let entrant = self.entries.at(index).get().entrant;
            let standing = Standing {
                score: played.results.totals[k],
                share: shares[k],
                paid: parts[k],
            };
            self.standings.at_mut(index).set(&standing);
            if standing.paid > 0 {
                currency.transfer(&entrant, standing.paid);
            }
            log_event(&Paid {
                entrant,
                index,
                score: standing.score,
                share: standing.share,
                paid: standing.paid,
            });
        }
        if n == 0 && pool > 0 {
            currency.transfer(&terms.organizer, pool);
        }
        self.pool.decrease(pool);

        let outcome = Outcome {
            revealed: n as u32,
            survivors: shares.iter().filter(|&&share| share > 0).count() as u32,
            winner: game::leader(shares).map(|k| indices[k]),
            seed: played.seed,
            pool,
        };
        // Exclusive, so that of two settlements in one block, one lands.
        self.outcome.set_exclusive(&outcome);
        log_event(&Settled {
            revealed: outcome.revealed,
            survivors: outcome.survivors,
            winner: outcome.winner,
            seed: outcome.seed,
            pool: outcome.pool,
        });
        outcome
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// The seats left, as of this block's start.
    pub fn seats_left(&self) -> u32 {
        self.seats.get_remaining_capacity().max(0) as u32
    }

    /// What the pool holds, as of this block's start.
    pub fn pool(&self) -> i128 {
        self.pool.get()
    }

    /// How many entries there are, once `seal` has numbered them.
    pub fn field(&self) -> Option<u32> {
        self.field.try_get().none_if_missing()
    }

    pub fn entry(&self, index: u32) -> Option<Ticket> {
        if self.field().is_none_or(|field| index >= field) {
            return None;
        }
        self.entries.at(index).try_get().none_if_missing()
    }

    /// Entry `index`'s machine, once revealed.
    pub fn machine(&self, index: u32) -> Option<Machine> {
        if index as usize >= MAX_SEATS {
            return None;
        }
        self.machines.at(index).try_get().none_if_missing()
    }

    /// How entry `index` did, once settled, if it revealed.
    pub fn standing(&self, index: u32) -> Option<Standing> {
        if index as usize >= MAX_SEATS {
            return None;
        }
        self.standings.at(index).try_get().none_if_missing()
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome.try_get().none_if_missing()
    }
}
