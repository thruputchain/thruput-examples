use crate::vrf::{self, Point, Proof};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::deletable::Deletable;
use thruput_sdk::storage::{Balance, Map, NNInt, Value};
use thruput_sdk::*;

/// A deal's id: see [`deal_id`].
pub type DealId = SHA256Hash;

/// The most rounds a dispute is drawn for. A round that ends short of its quorum, or tied, is
/// drawn again with new jurors; after the last, the escrow is split.
pub const MAX_ROUNDS: u32 = 3;

/// The longest a phase may be. Every deadline is at most two phases past a time on the chain, so
/// this keeps them all far from where a [`TimePoint`] ends.
pub const MAX_PHASE: TimeSpan = TimeSpan::from_days(365);

/// Gas to give `vote`: about twice the 0.4 million the RV32 guest measures, most of it the two
/// host calls that check the proof. See `tests/test_rv32.rs`.
pub const VOTE_GAS: u64 = 800_000;

/// Gas to give `draw`: enough for its costliest case. Hashing the round's base point tries
/// strings until one is a point, about one in four, and each try is a host call of 43 thousand
/// gas in the RV32 guest. A draw takes 0.25 to 0.4 million gas besides, so most cost under a
/// million, and one that takes all 256 tries 11.5 million. See `tests/test_rv32.rs`.
pub const DRAW_GAS: u64 = 12_000_000;

/// The items `draw` pays for: the round, and the three counters its votes and reveals create.
/// No call pays for more.
pub const DRAW_ITEMS: i128 = 4;

/// The items `join` pays for: the juror and their bond.
pub const JOIN_ITEMS: i128 = 2;

/// The most bytes an item the court stores can hold: a deal, whose two addresses and agreement
/// take 96, and whose amount and stage take the rest. A dispute takes up to 94 once answered, a
/// ballot 67, a juror 51 and a round 50.
pub const MAX_ITEM_BYTES: u32 = 115;

/// The item fee that pays for the largest item the court stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base_item_cost` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's
/// storage costs.
pub fn item_fee_needed(base_item_cost: u64, per_byte: u32) -> i128 {
    i128::from(base_item_cost) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// Tags a deal's id.
pub const DEAL_DOMAIN: &[u8] = b"thruput-examples/kleroterion/deal";

/// Tags a party's commitment to its share of a dispute's seed.
pub const SEED_DOMAIN: &[u8] = b"thruput-examples/kleroterion/seed";

/// Tags the seed a round's base point is hashed from.
pub const BASE_DOMAIN: &[u8] = b"thruput-examples/kleroterion/base";

/// Tags a juror's commitment to their vote.
pub const BALLOT_DOMAIN: &[u8] = b"thruput-examples/kleroterion/ballot";

/// How a court runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token deals, fees and bonds are paid in. Not the native token, which pays for the
    /// court's storage.
    pub currency: Address<ERC20Client>,
    /// What a juror bonds for a seat. Each seat is one chance to be drawn.
    pub bond: i128,
    /// What a juror puts at risk on each vote: taken from the bond when they vote, and back when
    /// they reveal it. A juror who votes and does not reveal loses it to the jury.
    pub stake: i128,
    /// What each party to a dispute pays to have it heard. The winner gets theirs back; the
    /// loser's pays the jurors who voted for the winner.
    pub fee: i128,
    /// How many jurors a round draws, on average.
    pub panel: u32,
    /// The fewest revealed votes a round needs for a verdict.
    pub quorum: u32,
    /// How long each step of a dispute is open: answering it, revealing the seed's shares,
    /// voting, and revealing votes.
    pub phase: TimeSpan,
    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

impl Terms {
    // Whether a court can run on these terms: see `initialize`.
    fn is_valid(&self) -> bool {
        let currency = self.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && self.bond > 0
            && self.stake > 0
            && self.stake <= self.bond
            && self.fee > 0
            && self.quorum > 0
            && self.panel >= self.quorum
            && self.phase > TimeSpan::from_nanos(0)
            && self.phase <= MAX_PHASE
            && self.item_fee >= 0
            && self.item_fee.checked_mul(DRAW_ITEMS).is_some()
    }
}

/// A side of a deal.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Party {
    Buyer = 0,
    Seller = 1,
}

impl Party {
    /// The other side.
    pub fn other(self) -> Party {
        match self {
            Party::Buyer => Party::Seller,
            Party::Seller => Party::Buyer,
        }
    }

    /// The byte a party is hashed as: 0 for the buyer, 1 for the seller.
    pub fn byte(self) -> u8 {
        match self {
            Party::Buyer => 0,
            Party::Seller => 1,
        }
    }
}

/// Where a deal is.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Stage {
    /// The escrow holds the amount.
    Open = 0,
    /// The buyer paid the seller.
    Released = 1,
    /// The seller gave the buyer their money back.
    Refunded = 2,
    /// A party disputed the deal, and it waits for a verdict.
    Disputed = 3,
    /// The dispute has its verdict, and the escrow is paid out.
    Settled = 4,
}

/// A sale with its price in escrow.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Deal {
    pub buyer: ContractAddress,
    pub seller: ContractAddress,
    pub amount: i128,
    /// The hash of what the parties agreed: the document jurors read if there is a dispute.
    pub agreement: SHA256Hash,
    pub stage: Stage,
}

/// The answering party's side of a dispute.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Answer {
    /// Their commitment to their share of the seed.
    pub commitment: SHA256Hash,
    /// When they answered. The jury is drawn from the jurors who joined before this block, so
    /// nobody can join knowing the seed.
    pub answered_at: TimePoint,
    /// The seats in the pool as this block began: what each round's threshold divides.
    pub seats: u64,
}

/// A deal one party disputed.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Dispute {
    pub disputer: Party,
    pub opened_at: TimePoint,
    /// The disputer's commitment to their share of the seed.
    pub commitment: SHA256Hash,
    pub answer: Option<Answer>,
    /// The rounds drawn so far.
    pub rounds: u32,
}

impl Dispute {
    fn commitment_of(&self, party: Party) -> Option<SHA256Hash> {
        if party == self.disputer {
            Some(self.commitment)
        } else {
            self.answer.map(|answer| answer.commitment)
        }
    }
}

/// A round of a dispute: a draw of jurors, who vote and then reveal their votes.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Round {
    /// `H`, hashed from both parties' shares of the seed and the round: see [`round_seed`]. A
    /// juror's output for the round is the hash of their secret times `H`.
    pub base: Point,
    /// An output draws its juror if its first 8 bytes, big-endian, are below this.
    pub threshold: u64,
    /// Votes are open for a phase from here, and reveals for the phase after.
    pub drawn_at: TimePoint,
}

/// A drawn juror's vote in a round.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Ballot {
    /// The juror's owner, whom `collect` pays even once the juror has left the pool.
    pub owner: ContractAddress,
    /// See [`ballot_commitment`].
    pub commitment: SHA256Hash,
    /// The party the juror voted for, once they reveal it.
    pub choice: Option<Party>,
    /// Whether the juror has collected their share.
    pub paid: bool,
}

/// A round's count: the ballots cast, and the votes revealed for each party.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Tally {
    pub cast: u32,
    pub buyer: u32,
    pub seller: u32,
}

impl Tally {
    /// The party with more revealed votes, if at least `quorum` are revealed and they are not
    /// tied.
    pub fn majority(&self, quorum: u32) -> Option<Party> {
        let revealed = self.buyer + self.seller;
        if revealed < quorum || self.buyer == self.seller {
            None
        } else if self.buyer > self.seller {
            Some(Party::Buyer)
        } else {
            Some(Party::Seller)
        }
    }

    /// Votes for `party`.
    pub fn votes_for(&self, party: Party) -> u32 {
        match party {
            Party::Buyer => self.buyer,
            Party::Seller => self.seller,
        }
    }

    /// Ballots cast and never revealed. Each lost its stake.
    pub fn unrevealed(&self) -> u32 {
        self.cast - self.buyer - self.seller
    }
}

/// How a dispute ended.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Verdict {
    /// Who the escrow went to. `None` if it was split.
    pub winner: Option<Party>,
    /// The round whose majority decided, if a jury did. A party that does not answer, or does
    /// not reveal its share of the seed, loses without one.
    pub jury: Option<u32>,
    /// What each juror in that majority collects.
    pub share: i128,
}

/// A member of the jury pool.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Juror {
    pub owner: ContractAddress,
    pub joined_at: TimePoint,
    /// When the juror left the pool, if they did. They can withdraw their bond two phases later.
    pub left_at: Option<TimePoint>,
}

/// Keys a party's revealed share of a dispute's seed.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct SaltId {
    pub deal: DealId,
    pub party: Party,
}

/// Keys a round of a dispute.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct RoundId {
    pub deal: DealId,
    pub round: u32,
}

/// Keys a juror's ballot in a round.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct BallotId {
    pub deal: DealId,
    pub round: u32,
    pub juror: Point,
}

/// Keys the votes for one party in a round.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct TallyId {
    pub deal: DealId,
    pub round: u32,
    pub party: Party,
}

#[contract_exception]
pub enum KleroterionError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a court can run on: see `initialize`.
    InvalidTerms = 3,
    /// A deal must be for more than nothing.
    InvalidAmount = 4,
    /// The seller is the buyer, nobody, or the court.
    InvalidSeller = 5,
    /// The buyer has a deal with this salt already.
    DealExists = 6,
    NoSuchDeal = 7,
    /// The caller is neither the deal's buyer nor its seller.
    NotAParty = 8,
    /// The call is the other party's to make.
    WrongParty = 9,
    /// The deal is not at the stage the call needs.
    WrongStage = 10,
    AlreadyAnswered = 11,
    /// Nobody has answered the dispute.
    NotAnswered = 12,
    /// The step the call belongs to is over.
    TooLate = 13,
    /// The step the call waits for is not over.
    TooEarly = 14,
    /// The salt does not open the party's commitment.
    WrongSalt = 15,
    /// The party revealed its share of the seed already.
    SaltRevealed = 16,
    /// A party has not revealed its share of the seed, so nobody can draw.
    SeedHidden = 17,
    /// No round has been drawn.
    NotDrawn = 18,
    /// The last round reached a verdict, so it is not drawn again.
    Decided = 19,
    /// The dispute has had all its rounds.
    NoRoundsLeft = 20,
    /// The last round reached no verdict, and another can be drawn.
    Undecided = 21,
    /// The identity is nobody's key: anyone can compute its outputs.
    InvalidKey = 22,
    AlreadyJoined = 23,
    NoSuchJuror = 24,
    /// The key belongs to another juror.
    NotYourKey = 25,
    /// The juror has left the pool.
    AlreadyLeft = 26,
    /// The juror has not left the pool.
    NotLeft = 27,
    /// The juror left less than two phases ago.
    StillBonded = 28,
    /// The bond does not hold a stake.
    BondTooSmall = 29,
    /// The juror joined after the dispute was answered, so its jury cannot include them.
    JoinedLate = 30,
    /// A party to the deal cannot judge it.
    PartyCannotJudge = 31,
    /// The proof does not check.
    BadProof = 32,
    /// The juror's output does not draw them this round.
    NotSelected = 33,
    AlreadyVoted = 34,
    /// The juror cast no ballot in the round.
    NoBallot = 35,
    /// The ballot's vote is revealed already.
    AlreadyRevealed = 36,
    /// The vote and salt do not open the ballot.
    WrongVote = 37,
    /// The dispute has no verdict yet.
    NotSettled = 38,
    /// The dispute ended without a jury.
    NoJury = 39,
    /// The ballot was not for the winner.
    NotInMajority = 40,
    AlreadyPaid = 41,
}

/// A buyer put a deal's price in escrow.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Opened {
    #[topic]
    pub deal: DealId,
    #[topic]
    pub buyer: ContractAddress,
    pub seller: ContractAddress,
    pub amount: i128,
}

/// The escrow went to one party without a dispute: released by the buyer, or refunded by the
/// seller.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Closed {
    #[topic]
    pub deal: DealId,
    pub stage: Stage,
}

/// A party disputed a deal. The other has a phase to answer.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Disputed {
    #[topic]
    pub deal: DealId,
    pub disputer: Party,
}

/// The other party answered, and the pool the jury comes from is fixed.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Answered {
    #[topic]
    pub deal: DealId,
    pub seats: u64,
}

/// A round was drawn. Each juror in the pool now checks, in private, whether it drew them.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Drawn {
    #[topic]
    pub deal: DealId,
    pub round: u32,
    pub base: Point,
    pub threshold: u64,
}

/// A drawn juror cast a ballot, and so showed that the round drew them.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Voted {
    #[topic]
    pub deal: DealId,
    #[topic]
    pub juror: Point,
    pub round: u32,
}

/// A juror's vote was revealed and counted.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Revealed {
    #[topic]
    pub deal: DealId,
    #[topic]
    pub juror: Point,
    pub round: u32,
    pub choice: Party,
}

/// A dispute reached its verdict, and the escrow was paid out.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Settled {
    #[topic]
    pub deal: DealId,
    pub verdict: Verdict,
}

/// A juror in the deciding majority was paid their share.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Collected {
    #[topic]
    pub deal: DealId,
    #[topic]
    pub juror: Point,
    pub amount: i128,
}

/// A juror joined the pool.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Joined {
    #[topic]
    pub juror: Point,
    #[topic]
    pub owner: ContractAddress,
}

/// A juror who left the pool withdrew their bond.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Withdrawn {
    #[topic]
    pub juror: Point,
    #[topic]
    pub owner: ContractAddress,
    pub amount: i128,
}

// The SHA-256 of `domain` and then each of `fields`.
fn tagged_hash(domain: &[u8], fields: &[&[u8]]) -> SHA256Hash {
    let mut hasher = Hasher::new();
    for field in core::iter::once(&domain).chain(fields) {
        hasher.update(field);
    }
    hasher.finish()
}

/// A deal's id: the SHA-256 of [`DEAL_DOMAIN`], the court's address, the buyer's address and a
/// salt the buyer picks.
pub fn deal_id(court: &ContractAddress, buyer: &ContractAddress, salt: &SHA256Hash) -> DealId {
    tagged_hash(DEAL_DOMAIN, &[court.as_ref(), buyer.as_ref(), &**salt])
}

/// A party's commitment to its share of a dispute's seed: the SHA-256 of [`SEED_DOMAIN`], the
/// court's address, the deal's id, the party's [`Party::byte`] and its salt.
///
/// The commitment names its party, so the other party cannot copy it and reveal whatever salt
/// the first reveals: the seed always has both parties' salts in it.
pub fn seed_commitment(
    court: &ContractAddress,
    deal: &DealId,
    party: Party,
    salt: &SHA256Hash,
) -> SHA256Hash {
    tagged_hash(
        SEED_DOMAIN,
        &[court.as_ref(), &**deal, &[party.byte()], &**salt],
    )
}

/// The seed a round's base point is hashed from: the SHA-256 of [`BASE_DOMAIN`], the court's
/// address, the deal's id, the buyer's salt, the seller's salt and the round, 4 bytes big-endian.
pub fn round_seed(
    court: &ContractAddress,
    deal: &DealId,
    buyer_salt: &SHA256Hash,
    seller_salt: &SHA256Hash,
    round: u32,
) -> SHA256Hash {
    tagged_hash(
        BASE_DOMAIN,
        &[
            court.as_ref(),
            &**deal,
            &**buyer_salt,
            &**seller_salt,
            &round.to_be_bytes(),
        ],
    )
}

/// A juror's commitment to their vote: the SHA-256 of [`BALLOT_DOMAIN`], the court's address, the
/// deal's id, the round, 4 bytes big-endian, the juror's key, the choice's [`Party::byte`] and a
/// salt.
///
/// The commitment names the juror, so another juror cannot copy it and reveal whatever it
/// turns out to hold.
pub fn ballot_commitment(
    court: &ContractAddress,
    deal: &DealId,
    round: u32,
    juror: &Point,
    choice: Party,
    salt: &SHA256Hash,
) -> SHA256Hash {
    tagged_hash(
        BALLOT_DOMAIN,
        &[
            court.as_ref(),
            &**deal,
            &round.to_be_bytes(),
            juror,
            &[choice.byte()],
            &**salt,
        ],
    )
}

/// An escrow whose disputes go to a jury drawn in secret.
///
/// A buyer puts a deal's price in escrow. The buyer releases it to the seller, or the seller
/// refunds it, or either disputes the deal. A dispute goes to jurors drawn from a pool. Each
/// juror bonded the currency for a seat and registered a Ristretto255 key. A round's draw is a
/// verifiable random function of each juror's key: only the juror can tell whether a round drew
/// them, so nobody knows who the jury is until its members vote, and nobody can lean on a juror
/// beforehand. Votes are committed and then revealed, so no juror sees another's vote before
/// casting their own.
///
/// The draw's seed is both parties' secrets, committed before either is revealed: neither party
/// can choose the jury, and a party that does not reveal loses. The pool is the jurors who
/// joined before the dispute was answered, when nobody yet knows the seed.
///
/// The loser's fee pays the jurors who voted for the winner. A juror who votes and does not
/// reveal loses a stake to the jury. See the README for what this does and does not prevent.
#[thruput_sdk::storage]
pub struct Kleroterion {
    terms: Value<Terms>,
    deals: Map<DealId, Value<Deal>>,
    disputes: Map<DealId, Value<Dispute>>,
    // Each party's share of the seed, apart from the dispute, so that the parties' reveals in one
    // block do not conflict.
    salts: Map<SaltId, Value<SHA256Hash>>,
    rounds: Map<RoundId, Value<Round>>,
    ballots: Map<BallotId, Value<Ballot>>,
    // Ballots cast in each round, and votes revealed for each party. Each vote and reveal adds
    // one, and additions merge, so a whole jury lands in one block.
    ballots_cast: Map<RoundId, NNInt>,
    tallies: Map<TallyId, NNInt>,
    verdicts: Map<DealId, Value<Verdict>>,
    jurors: Map<Point, Value<Juror>>,
    // Each juror's bond, less the stakes of ballots they have not revealed.
    bonds: Map<Point, Balance>,
    // A seat for each juror who has not left. Joining adds one and leaving takes one away; both
    // merge.
    seats: NNInt,
}

// What a dispute came to, before anyone is paid.
enum Ruling {
    // A party won because the other did not answer, or did not reveal its share of the seed.
    Default(Party),
    // A round's majority decided.
    Jury {
        winner: Party,
        round: u32,
        votes: u32,
    },
    // No round reached a verdict, or neither party revealed its share.
    Split,
}

impl Kleroterion {
    fn load_terms(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NotInitialized)
    }

    fn deal_of(&self, id: &DealId) -> Deal {
        self.deals
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NoSuchDeal)
    }

    // The deal, which must be at `stage`.
    fn deal_at(&self, id: &DealId, stage: Stage) -> Deal {
        let deal = self.deal_of(id);
        ensure(deal.stage == stage, KleroterionError::WrongStage);
        deal
    }

    // Move the deal to `stage`. Exclusive, so that of two calls in one block that would each move
    // it, and each pay out, one lands.
    fn move_to(&mut self, id: &DealId, deal: &Deal, stage: Stage) {
        self.deals
            .at_mut(id)
            .set_exclusive(&Deal { stage, ..*deal });
    }

    fn dispute_of(&self, id: &DealId) -> Dispute {
        self.disputes
            .at(id)
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::WrongStage)
    }

    fn party_of(deal: &Deal, who: &ContractAddress) -> Party {
        if *who == deal.buyer {
            Party::Buyer
        } else if *who == deal.seller {
            Party::Seller
        } else {
            throw(KleroterionError::NotAParty)
        }
    }

    fn address_of(deal: &Deal, party: Party) -> ContractAddress {
        match party {
            Party::Buyer => deal.buyer,
            Party::Seller => deal.seller,
        }
    }

    fn salt_of(&self, deal: &DealId, party: Party) -> Option<SHA256Hash> {
        self.salts
            .at(&SaltId { deal: *deal, party })
            .try_get()
            .none_if_missing()
    }

    fn round_of(&self, deal: &DealId, round: u32) -> Round {
        self.rounds
            .at(&RoundId { deal: *deal, round })
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NotDrawn)
    }

    // The dispute's last round drawn, and its number.
    fn last_round(&self, deal: &DealId, dispute: &Dispute) -> (u32, Round) {
        ensure(dispute.rounds > 0, KleroterionError::NotDrawn);
        let round = dispute.rounds - 1;
        (round, self.round_of(deal, round))
    }

    fn count(counter: &NNInt) -> u32 {
        let value = counter.try_get().none_if_missing().unwrap_or(0);
        // Each ballot took a seat's bond to cast, so no count comes near this.
        u32::try_from(value).expect("a count fits in 32 bits")
    }

    fn tally_of(&self, deal: &DealId, round: u32) -> Tally {
        let revealed_for = |party| {
            Self::count(&self.tallies.at(&TallyId {
                deal: *deal,
                round,
                party,
            }))
        };
        Tally {
            cast: Self::count(&self.ballots_cast.at(&RoundId { deal: *deal, round })),
            buyer: revealed_for(Party::Buyer),
            seller: revealed_for(Party::Seller),
        }
    }

    fn juror_of(&self, key: &Point) -> Juror {
        self.jurors
            .at(key)
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NoSuchJuror)
    }

    // The juror with `key`, who must be the caller.
    fn own_juror(&self, key: &Point) -> Juror {
        let juror = self.juror_of(key);
        ensure(juror.owner == get_caller(), KleroterionError::NotYourKey);
        juror
    }

    fn seats_now(&self) -> u64 {
        let seats = self.seats.try_get().none_if_missing().unwrap_or(0);
        u64::try_from(seats).expect("seats are never negative")
    }

    // What the dispute came to by `now`, or a throw saying why it has come to nothing yet.
    fn rule(&self, terms: &Terms, id: &DealId, dispute: &Dispute, now: TimePoint) -> Ruling {
        let Some(answer) = dispute.answer else {
            ensure(
                now >= dispute.opened_at + terms.phase,
                KleroterionError::TooEarly,
            );
            return Ruling::Default(dispute.disputer);
        };
        let buyer_salt = self.salt_of(id, Party::Buyer);
        let seller_salt = self.salt_of(id, Party::Seller);
        if buyer_salt.is_none() || seller_salt.is_none() {
            ensure(
                now >= answer.answered_at + terms.phase,
                KleroterionError::TooEarly,
            );
            return match (buyer_salt, seller_salt) {
                (Some(_), None) => Ruling::Default(Party::Buyer),
                (None, Some(_)) => Ruling::Default(Party::Seller),
                _ => Ruling::Split,
            };
        }
        let (number, round) = self.last_round(id, dispute);
        ensure(
            now >= round.drawn_at + terms.phase * 2,
            KleroterionError::TooEarly,
        );
        let tally = self.tally_of(id, number);
        if let Some(winner) = tally.majority(terms.quorum) {
            return Ruling::Jury {
                winner,
                round: number,
                votes: tally.votes_for(winner),
            };
        }
        ensure(dispute.rounds == MAX_ROUNDS, KleroterionError::Undecided);
        Ruling::Split
    }

    // The stakes lost in every round of the dispute: one for each ballot never revealed.
    fn forfeits(&self, terms: &Terms, id: &DealId, dispute: &Dispute) -> i128 {
        let unrevealed: u32 = (0..dispute.rounds)
            .map(|round| self.tally_of(id, round).unrevealed())
            .sum();
        // Each forfeit is a stake the court holds, so their sum is tokens that exist.
        terms.stake * i128::from(unrevealed)
    }

    fn pay(terms: &Terms, to: &ContractAddress, amount: i128) {
        if amount > 0 {
            terms.currency.client().transfer(to, amount);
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
    throws(KleroterionError, thruput_erc20_if::ERC20Error),
    emits(
        Opened, Closed, Disputed, Answered, Drawn, Voted, Revealed, Settled, Collected, Joined,
        Withdrawn
    )
)]
impl Kleroterion {
    /// Start the court. Call it in the transaction that deploys the contract.
    ///
    /// The currency is a token other than this contract and the native token, which pays for the
    /// court's storage. The bond, stake and fee are more than nothing, and the stake is no more
    /// than the bond. The quorum is at least 1 and no more than the panel. The phase is more than
    /// nothing and at most [`MAX_PHASE`], and the item fee is not negative. On a network that
    /// prices storage, send the contract's address the native tokens for its own items before
    /// deploying it: its terms and its count of seats.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            KleroterionError::AlreadyInitialized,
        );
        ensure(terms.is_valid(), KleroterionError::InvalidTerms);
        self.terms.set_exclusive(&terms);
        self.seats.set(0);
    }

    /// Open a deal with `seller` for `amount` of the currency, on an allowance, and hold it in
    /// escrow. `agreement` is the hash of what was agreed, and `salt` makes the id: see
    /// [`deal_id`]. Returns the id.
    ///
    /// The caller, the buyer, pays the item fee for the deal, in native tokens on an allowance.
    pub fn open(
        &mut self,
        seller: ContractAddress,
        amount: i128,
        agreement: SHA256Hash,
        salt: SHA256Hash,
    ) -> DealId {
        let terms = self.load_terms();
        let buyer = get_caller();
        let court = get_current_address();
        ensure(
            seller != buyer && seller != ContractAddress::default() && seller != court,
            KleroterionError::InvalidSeller,
        );
        ensure(amount > 0, KleroterionError::InvalidAmount);
        let id = deal_id(&court, &buyer, &salt);
        let mut entry = self.deals.at_mut(&id);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            KleroterionError::DealExists,
        );
        // Exclusive, so that of two openings with one salt in one block, one lands.
        entry.set_exclusive(&Deal {
            buyer,
            seller,
            amount,
            agreement,
            stage: Stage::Open,
        });
        terms
            .currency
            .client()
            .transfer_from(&buyer, &court, amount);
        Self::charge(&terms, &buyer, 1);
        log_event(&Opened {
            deal: id,
            buyer,
            seller,
            amount,
        });
        id
    }

    /// Pay the seller. Only the buyer may, and only while the deal is open.
    pub fn release(&mut self, id: DealId) {
        let terms = self.load_terms();
        let deal = self.deal_at(&id, Stage::Open);
        ensure(
            Self::party_of(&deal, &get_caller()) == Party::Buyer,
            KleroterionError::WrongParty,
        );
        self.move_to(&id, &deal, Stage::Released);
        Self::pay(&terms, &deal.seller, deal.amount);
        log_event(&Closed {
            deal: id,
            stage: Stage::Released,
        });
    }

    /// Give the buyer their money back. Only the seller may, and only while the deal is open.
    pub fn refund(&mut self, id: DealId) {
        let terms = self.load_terms();
        let deal = self.deal_at(&id, Stage::Open);
        ensure(
            Self::party_of(&deal, &get_caller()) == Party::Seller,
            KleroterionError::WrongParty,
        );
        self.move_to(&id, &deal, Stage::Refunded);
        Self::pay(&terms, &deal.buyer, deal.amount);
        log_event(&Closed {
            deal: id,
            stage: Stage::Refunded,
        });
    }

    /// Dispute an open deal, as its buyer or its seller, with `commitment` to a share of the seed
    /// the jury is drawn with: see [`seed_commitment`]. The caller pays the fee, in the currency
    /// on an allowance, and the item fee for the dispute.
    ///
    /// The other party has a phase to answer, or loses.
    pub fn open_dispute(&mut self, id: DealId, commitment: SHA256Hash) {
        let terms = self.load_terms();
        let deal = self.deal_at(&id, Stage::Open);
        let caller = get_caller();
        let disputer = Self::party_of(&deal, &caller);
        self.move_to(&id, &deal, Stage::Disputed);
        self.disputes.at_mut(&id).set_exclusive(&Dispute {
            disputer,
            opened_at: get_block_timepoint(),
            commitment,
            answer: None,
            rounds: 0,
        });
        terms
            .currency
            .client()
            .transfer_from(&caller, &get_current_address(), terms.fee);
        Self::charge(&terms, &caller, 1);
        log_event(&Disputed { deal: id, disputer });
    }

    /// Answer a dispute, as the party that did not open it, within a phase of its opening, with
    /// `commitment` to a share of the seed. The caller pays the fee.
    ///
    /// This fixes the pool: the jurors who joined before this block, and the seats they hold.
    /// Each party then has a phase to reveal its share, or loses.
    pub fn answer(&mut self, id: DealId, commitment: SHA256Hash) {
        let terms = self.load_terms();
        let deal = self.deal_at(&id, Stage::Disputed);
        let mut dispute = self.dispute_of(&id);
        let caller = get_caller();
        ensure(
            Self::party_of(&deal, &caller) == dispute.disputer.other(),
            KleroterionError::WrongParty,
        );
        ensure(dispute.answer.is_none(), KleroterionError::AlreadyAnswered);
        let now = get_block_timepoint();
        ensure(
            now < dispute.opened_at + terms.phase,
            KleroterionError::TooLate,
        );
        let seats = self.seats_now();
        dispute.answer = Some(Answer {
            commitment,
            answered_at: now,
            seats,
        });
        self.disputes.at_mut(&id).set_exclusive(&dispute);
        terms
            .currency
            .client()
            .transfer_from(&caller, &get_current_address(), terms.fee);
        log_event(&Answered { deal: id, seats });
    }

    /// Reveal the caller's share of the seed: the salt its commitment hides. Within a phase of the
    /// answer. The caller pays the item fee for the share.
    pub fn reveal_seed(&mut self, id: DealId, salt: SHA256Hash) {
        let terms = self.load_terms();
        let deal = self.deal_at(&id, Stage::Disputed);
        let dispute = self.dispute_of(&id);
        let caller = get_caller();
        let party = Self::party_of(&deal, &caller);
        let answer = dispute.answer.or_throw(KleroterionError::NotAnswered);
        ensure(
            get_block_timepoint() < answer.answered_at + terms.phase,
            KleroterionError::TooLate,
        );
        ensure(
            dispute.commitment_of(party)
                == Some(seed_commitment(&get_current_address(), &id, party, &salt)),
            KleroterionError::WrongSalt,
        );
        let mut entry = self.salts.at_mut(&SaltId { deal: id, party });
        ensure(
            entry.try_get().none_if_missing().is_none(),
            KleroterionError::SaltRevealed,
        );
        entry.set(&salt);
        Self::charge(&terms, &caller, 1);
    }

    /// Draw the next round of a dispute whose parties have both revealed their shares of the
    /// seed: the first, or one after a round that ended without a verdict. Anyone may call it.
    /// Returns the round.
    ///
    /// The round's base point is hashed from both shares and the round; its threshold draws the
    /// panel, on average, from the seats the pool had when the dispute was answered. The caller
    /// pays the item fee for the round and its counts. Give it [`DRAW_GAS`].
    pub fn draw(&mut self, id: DealId) -> u32 {
        let terms = self.load_terms();
        self.deal_at(&id, Stage::Disputed);
        let mut dispute = self.dispute_of(&id);
        let answer = dispute.answer.or_throw(KleroterionError::NotAnswered);
        let (Some(buyer_salt), Some(seller_salt)) = (
            self.salt_of(&id, Party::Buyer),
            self.salt_of(&id, Party::Seller),
        ) else {
            throw(KleroterionError::SeedHidden)
        };
        let now = get_block_timepoint();
        if dispute.rounds > 0 {
            let (number, last) = self.last_round(&id, &dispute);
            ensure(
                now >= last.drawn_at + terms.phase * 2,
                KleroterionError::TooEarly,
            );
            ensure(
                self.tally_of(&id, number).majority(terms.quorum).is_none(),
                KleroterionError::Decided,
            );
            ensure(dispute.rounds < MAX_ROUNDS, KleroterionError::NoRoundsLeft);
        }

        let number = dispute.rounds;
        let seed = round_seed(
            &get_current_address(),
            &id,
            &buyer_salt,
            &seller_salt,
            number,
        );
        let round = Round {
            base: vrf::hash_to_point(&seed).expect("256 hashes hold a point"),
            threshold: vrf::threshold(terms.panel, answer.seats),
            drawn_at: now,
        };
        // Two draws in one block write the same round, so they do not conflict, and nothing else
        // happens twice.
        self.rounds
            .at_mut(&RoundId {
                deal: id,
                round: number,
            })
            .set(&round);
        dispute.rounds = number + 1;
        self.disputes.at_mut(&id).set(&dispute);
        Self::charge(&terms, &get_caller(), DRAW_ITEMS);
        log_event(&Drawn {
            deal: id,
            round: number,
            base: round.base,
            threshold: round.threshold,
        });
        number
    }

    /// Vote in the dispute's current round, as the juror with `key`, within a phase of its draw.
    /// `proof` shows that the round drew the juror: see [`vrf::verify`]. `commitment` hides the
    /// vote: see [`ballot_commitment`].
    ///
    /// The juror must have joined before the dispute was answered, must not have left, and must
    /// not be a party to the deal. Their stake moves out of their bond until they reveal the vote.
    /// They pay the item fee for the ballot. Give it [`VOTE_GAS`].
    pub fn vote(&mut self, id: DealId, key: Point, proof: Proof, commitment: SHA256Hash) {
        let terms = self.load_terms();
        let owner = get_caller();
        let juror = self.own_juror(&key);
        ensure(juror.left_at.is_none(), KleroterionError::AlreadyLeft);
        let deal = self.deal_at(&id, Stage::Disputed);
        ensure(
            owner != deal.buyer && owner != deal.seller,
            KleroterionError::PartyCannotJudge,
        );
        let dispute = self.dispute_of(&id);
        let answer = dispute.answer.or_throw(KleroterionError::NotAnswered);
        let (number, round) = self.last_round(&id, &dispute);
        ensure(
            juror.joined_at < answer.answered_at,
            KleroterionError::JoinedLate,
        );
        ensure(
            get_block_timepoint() < round.drawn_at + terms.phase,
            KleroterionError::TooLate,
        );
        let output =
            vrf::verify(&owner, &key, &round.base, &proof).or_throw(KleroterionError::BadProof);
        ensure(
            vrf::is_drawn(&output, round.threshold),
            KleroterionError::NotSelected,
        );

        let mut entry = self.ballots.at_mut(&BallotId {
            deal: id,
            round: number,
            juror: key,
        });
        ensure(
            entry.try_get().none_if_missing().is_none(),
            KleroterionError::AlreadyVoted,
        );
        // Exclusive, so that of two ballots from one juror in one block, one lands.
        entry.set_exclusive(&Ballot {
            owner,
            commitment,
            choice: None,
            paid: false,
        });
        let mut bond = self.bonds.at_mut(&key);
        ensure(bond.get() >= terms.stake, KleroterionError::BondTooSmall);
        bond.decrease(terms.stake);
        self.ballots_cast
            .at_mut(&RoundId {
                deal: id,
                round: number,
            })
            .inc(1);
        Self::charge(&terms, &owner, 1);
        log_event(&Voted {
            deal: id,
            juror: key,
            round: number,
        });
    }

    /// Reveal the vote in the juror with `key`'s ballot in the current round: `choice`, with the
    /// salt the ballot's commitment hides. In the phase after voting closes. Anyone who knows the
    /// salt may call it. The juror's stake goes back to their bond.
    pub fn reveal(&mut self, id: DealId, key: Point, choice: Party, salt: SHA256Hash) {
        let terms = self.load_terms();
        self.deal_at(&id, Stage::Disputed);
        let dispute = self.dispute_of(&id);
        let (number, round) = self.last_round(&id, &dispute);
        let now = get_block_timepoint();
        ensure(
            now >= round.drawn_at + terms.phase,
            KleroterionError::TooEarly,
        );
        ensure(
            now < round.drawn_at + terms.phase * 2,
            KleroterionError::TooLate,
        );
        let mut entry = self.ballots.at_mut(&BallotId {
            deal: id,
            round: number,
            juror: key,
        });
        let mut ballot = entry
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NoBallot);
        ensure(ballot.choice.is_none(), KleroterionError::AlreadyRevealed);
        ensure(
            ballot.commitment
                == ballot_commitment(&get_current_address(), &id, number, &key, choice, &salt),
            KleroterionError::WrongVote,
        );
        ballot.choice = Some(choice);
        // Exclusive, so that of two reveals of one ballot in one block, one lands.
        entry.set_exclusive(&ballot);
        self.tallies
            .at_mut(&TallyId {
                deal: id,
                round: number,
                party: choice,
            })
            .inc(1);
        self.bonds.at_mut(&key).lazy_increase(terms.stake);
        log_event(&Revealed {
            deal: id,
            juror: key,
            round: number,
            choice,
        });
    }

    /// Settle a dispute, once it has come to something, and pay out. Anyone may call it, and the
    /// caller pays the item fee for the verdict. Returns the verdict.
    ///
    /// - A dispute nobody answered within a phase goes to the disputer.
    /// - A party that revealed its share of the seed wins against one that did not. If neither
    ///   did, the escrow is split.
    /// - Otherwise the last round decides, once its reveals close, if it has at least the quorum
    ///   of revealed votes and they are not tied. If it has not, another round is drawn, up to
    ///   [`MAX_ROUNDS`]; after the last, the escrow is split.
    ///
    /// The winner gets the escrow and their fee back. With a jury, the loser's fee and every
    /// stake lost for not revealing are shared by the jurors who voted for the winner, who each
    /// [`collect`](KleroterionClient::collect) a share; what does not divide goes to the winner.
    /// Without one, the winner takes both fees. When the escrow is split, so are the lost
    /// stakes, the buyer taking any odd unit, and each party gets its fee back.
    pub fn settle(&mut self, id: DealId) -> Verdict {
        let terms = self.load_terms();
        let deal = self.deal_at(&id, Stage::Disputed);
        let dispute = self.dispute_of(&id);
        let ruling = self.rule(&terms, &id, &dispute, get_block_timepoint());
        let forfeits = self.forfeits(&terms, &id, &dispute);
        let fees = if dispute.answer.is_some() {
            2 * terms.fee
        } else {
            terms.fee
        };

        let verdict = match ruling {
            Ruling::Default(winner) => {
                let total = deal.amount + fees + forfeits;
                Self::pay(&terms, &Self::address_of(&deal, winner), total);
                Verdict {
                    winner: Some(winner),
                    jury: None,
                    share: 0,
                }
            }
            Ruling::Jury {
                winner,
                round,
                votes,
            } => {
                let pool = terms.fee + forfeits;
                let share = pool / i128::from(votes);
                let rest = pool - share * i128::from(votes);
                let total = deal.amount + terms.fee + rest;
                Self::pay(&terms, &Self::address_of(&deal, winner), total);
                Verdict {
                    winner: Some(winner),
                    jury: Some(round),
                    share,
                }
            }
            Ruling::Split => {
                let total = deal.amount + forfeits;
                let half = total / 2;
                Self::pay(&terms, &deal.buyer, total - half + terms.fee);
                Self::pay(&terms, &deal.seller, half + terms.fee);
                Verdict {
                    winner: None,
                    jury: None,
                    share: 0,
                }
            }
        };
        self.move_to(&id, &deal, Stage::Settled);
        self.verdicts.at_mut(&id).set(&verdict);
        Self::charge(&terms, &get_caller(), 1);
        log_event(&Settled { deal: id, verdict });
        verdict
    }

    /// Pay the juror with `key` their share, if they voted for the winner in the round that
    /// decided. Anyone may call it, since it only pays the juror's owner. Returns the amount.
    pub fn collect(&mut self, id: DealId, key: Point) -> i128 {
        let terms = self.load_terms();
        let verdict = self
            .verdicts
            .at(&id)
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NotSettled);
        let (Some(winner), Some(round)) = (verdict.winner, verdict.jury) else {
            throw(KleroterionError::NoJury)
        };
        let mut entry = self.ballots.at_mut(&BallotId {
            deal: id,
            round,
            juror: key,
        });
        let mut ballot = entry
            .try_get()
            .none_if_missing()
            .or_throw(KleroterionError::NoBallot);
        ensure(
            ballot.choice == Some(winner),
            KleroterionError::NotInMajority,
        );
        ensure(!ballot.paid, KleroterionError::AlreadyPaid);
        ballot.paid = true;
        // Exclusive, so that of two collections in one block, one lands.
        entry.set_exclusive(&ballot);
        Self::pay(&terms, &ballot.owner, verdict.share);
        log_event(&Collected {
            deal: id,
            juror: key,
            amount: verdict.share,
        });
        verdict.share
    }

    /// Join the jury pool with a Ristretto255 key, and bond for its seat, in the currency on an
    /// allowance. `proof` shows the caller holds the key's secret: a proof with the standard
    /// generator as its base, whose `gamma` is the key itself.
    ///
    /// The juror pays the item fee for their seat and their bond.
    pub fn join(&mut self, key: Point, proof: Proof) {
        let terms = self.load_terms();
        let owner = get_caller();
        ensure(key != vrf::IDENTITY, KleroterionError::InvalidKey);
        ensure(
            proof.gamma == key && vrf::verify(&owner, &key, &vrf::BASEPOINT, &proof).is_some(),
            KleroterionError::BadProof,
        );
        let mut entry = self.jurors.at_mut(&key);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            KleroterionError::AlreadyJoined,
        );
        // Exclusive, so that of two joins with one key in one block, one lands.
        entry.set_exclusive(&Juror {
            owner,
            joined_at: get_block_timepoint(),
            left_at: None,
        });
        terms
            .currency
            .client()
            .transfer_from(&owner, &get_current_address(), terms.bond);
        self.bonds.at_mut(&key).lazy_increase(terms.bond);
        self.seats.inc(1);
        Self::charge(&terms, &owner, JOIN_ITEMS);
        log_event(&Joined { juror: key, owner });
    }

    /// Leave the pool. The juror's seat stops counting for disputes answered from the next
    /// block, and they can vote no more, but they can still reveal what they voted. Their bond
    /// can be withdrawn two phases later, once every reveal they could owe has closed.
    pub fn leave(&mut self, key: Point) {
        let mut juror = self.own_juror(&key);
        ensure(juror.left_at.is_none(), KleroterionError::AlreadyLeft);
        juror.left_at = Some(get_block_timepoint());
        self.jurors.at_mut(&key).set_exclusive(&juror);
        self.seats.inc(-1);
    }

    /// Withdraw the bond of a juror who left two phases ago or more, and remove them from the
    /// pool. Returns the amount.
    pub fn withdraw(&mut self, key: Point) -> i128 {
        let terms = self.load_terms();
        let juror = self.own_juror(&key);
        let left_at = juror.left_at.or_throw(KleroterionError::NotLeft);
        ensure(
            get_block_timepoint() >= left_at + terms.phase * 2,
            KleroterionError::StillBonded,
        );
        let mut bond = self.bonds.at_mut(&key);
        let amount = bond.get();
        bond.decrease(amount);
        // Exclusive, so that of two withdrawals in one block, one lands.
        self.jurors.at_mut(&key).delete_exclusive();
        Self::pay(&terms, &juror.owner, amount);
        log_event(&Withdrawn {
            juror: key,
            owner: juror.owner,
            amount,
        });
        amount
    }

    pub fn terms(&self) -> Terms {
        self.load_terms()
    }

    pub fn deal(&self, id: DealId) -> Option<Deal> {
        self.deals.at(&id).try_get().none_if_missing()
    }

    pub fn dispute(&self, id: DealId) -> Option<Dispute> {
        self.disputes.at(&id).try_get().none_if_missing()
    }

    pub fn round(&self, id: DealId, round: u32) -> Option<Round> {
        self.rounds
            .at(&RoundId { deal: id, round })
            .try_get()
            .none_if_missing()
    }

    /// A round's count, as of this block's start.
    pub fn tally(&self, id: DealId, round: u32) -> Tally {
        self.tally_of(&id, round)
    }

    pub fn ballot(&self, id: DealId, round: u32, key: Point) -> Option<Ballot> {
        self.ballots
            .at(&BallotId {
                deal: id,
                round,
                juror: key,
            })
            .try_get()
            .none_if_missing()
    }

    pub fn verdict(&self, id: DealId) -> Option<Verdict> {
        self.verdicts.at(&id).try_get().none_if_missing()
    }

    pub fn juror(&self, key: Point) -> Option<Juror> {
        self.jurors.at(&key).try_get().none_if_missing()
    }

    /// What the juror's bond holds, less the stakes of ballots they have not revealed.
    pub fn bond(&self, key: Point) -> i128 {
        self.bonds.at(&key).get()
    }

    /// The seats in the pool, as of this block's start.
    pub fn seats(&self) -> u64 {
        self.seats_now()
    }
}
