use crate::solve::{self, Bid, MAX_LOTS, MAX_VALUE};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::storage::{Array, Deletable, NNInt, Value};
use thruput_sdk::*;

/// The most seats an auction has. A seat holds one sealed bid.
pub const MAX_SEATS: u32 = 128;

/// The largest deposit a seat takes, so that no refund overflows.
pub const MAX_DEPOSIT: i128 = 1 << 100;

/// Gas to give `close`: at least twice the costliest close, as `tests/test_rv32.rs` checks.
pub const CLOSE_GAS: u64 = 160_000_000;

/// Tags the hash that seals a bid.
pub const COMMIT_DOMAIN: &[u8] = b"thruput-examples/allotment/commit";

/// What a seller offers, and on what terms. Fixed when the auction starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token bids are paid in.
    pub currency: Address<ERC20Client>,

    /// One reserve for each lot: the least the seller takes for it.
    pub reserves: VecM<i128, MAX_LOTS>,

    /// How many seats bidders may take, at most [`MAX_SEATS`].
    pub seats: u32,

    /// What a seat costs the bidder, whatever happens to its bid. It goes to the seller.
    pub fee: i128,

    /// What a seat loses if its bid is never revealed, shared by the bids that are.
    pub bond: i128,

    /// When sealing ends and revealing starts.
    pub commit_end: TimePoint,

    /// When revealing ends, and anyone may close the auction.
    pub reveal_end: TimePoint,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Auction {
    pub seller: ContractAddress,
    pub terms: Terms,
}

/// A sealed bid, and the deposit that backs it.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Seat {
    pub bidder: ContractAddress,
    /// The [`commitment`] to the bid.
    pub commitment: SHA256Hash,
    /// Covers the fee, the bond until the bid is revealed, and the bid's price if it wins.
    pub deposit: i128,
}

/// A winning bid, and its price.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Win {
    pub seat: u32,
    pub bidder: ContractAddress,
    pub bundle: u32,
    pub value: i128,
    pub price: i128,
}

/// How the auction came out.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Outcome {
    /// The winning bids, in the order of the lowest lot each holds. No two share a lot.
    pub wins: VecM<Win, MAX_LOTS>,
    /// The sum of the winning bids, plus the reserves of the lots left unsold.
    pub welfare: i128,
    /// The sum of the winners' prices.
    pub revenue: i128,
    /// Seats taken.
    pub sealed: u32,
    /// Bids revealed.
    pub revealed: u32,
    /// What each revealed seat gets of the bonds lost by seats never revealed.
    pub bond_share: i128,
}

#[contract_exception]
pub enum AllotmentError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones an auction can run on: see `initialize`.
    InvalidTerms = 3,
    /// Sealing has ended.
    SealingClosed = 4,
    /// This is not the time to reveal: sealing has not ended, or revealing has.
    NotRevealing = 5,
    /// Revealing has not ended.
    StillRevealing = 6,
    NoSuchSeat = 7,
    SeatTaken = 8,
    /// Nobody has sealed a bid in this seat.
    EmptySeat = 9,
    /// The deposit is below the fee and the bond, or above [`MAX_DEPOSIT`].
    BadDeposit = 10,
    /// The bid names no lot, a lot the auction does not have, or a value outside 1 to
    /// [`MAX_VALUE`].
    InvalidBid = 11,
    /// The bid is worth more than the seat's deposit, less the fee, can pay.
    NotCovered = 12,
    /// The bid and salt do not hash to the seat's commitment.
    WrongReveal = 13,
    AlreadyRevealed = 14,
    AlreadyClosed = 15,
    NotClosed = 16,
    /// The seat has no deposit left to return: it was claimed, or was never taken.
    NothingToClaim = 17,
    NoSuchLot = 18,
}

#[derive(Event, Clone, Debug)]
pub struct Sealed {
    #[topic]
    pub seat: u32,
    #[topic]
    pub bidder: ContractAddress,
    pub deposit: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub seat: u32,
    pub bundle: u32,
    pub value: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Closed {
    pub winners: u32,
    pub welfare: i128,
    pub revenue: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub seat: u32,
    #[topic]
    pub bidder: ContractAddress,
    pub refund: i128,
}

/// The commitment that seals `bid` in `seat` of the auction at `auction`, for `bidder`.
///
/// The SHA-256 of [`COMMIT_DOMAIN`], the auction, the seat, the bidder, the bundle, the value and
/// the salt, integers big-endian. The salt is random, so that nobody can guess the bid.
pub fn commitment(
    auction: &ContractAddress,
    seat: u32,
    bidder: &ContractAddress,
    bid: &Bid,
    salt: &SHA256Hash,
) -> SHA256Hash {
    const TAG_LEN: usize = COMMIT_DOMAIN.len();
    let mut bytes = [0u8; TAG_LEN + 32 + 4 + 32 + 4 + 16 + 32];
    let (tag, rest) = bytes.split_at_mut(TAG_LEN);
    tag.copy_from_slice(COMMIT_DOMAIN);
    let (field, rest) = rest.split_at_mut(32);
    field.copy_from_slice(auction.as_ref());
    let (field, rest) = rest.split_at_mut(4);
    field.copy_from_slice(&seat.to_be_bytes());
    let (field, rest) = rest.split_at_mut(32);
    field.copy_from_slice(bidder.as_ref());
    let (field, rest) = rest.split_at_mut(4);
    field.copy_from_slice(&bid.bundle.to_be_bytes());
    let (field, rest) = rest.split_at_mut(16);
    field.copy_from_slice(&bid.value.to_be_bytes());
    rest.copy_from_slice(&**salt);
    sha256(&bytes)
}

/// A sealed-bid package auction: bids on bundles of lots, sold by an exact solve at VCG prices.
///
/// On a network that prices storage, the seller funds the contract's items before deploying it:
/// three, and at most two a seat. Claims delete a seat's items.
#[thruput_sdk::storage]
pub struct Allotment {
    auction: Value<Auction>,
    // A bidder picks a seat, so sealing and revealing write only their own.
    seats: Array<Value<Seat>, { MAX_SEATS as usize }>,
    bids: Array<Value<Bid>, { MAX_SEATS as usize }>,
    // Seats taken. Additions merge, so a crowd seals in one block.
    sealed: NNInt,
    outcome: Value<Outcome>,
}

impl Allotment {
    fn require_auction(&self) -> Auction {
        self.auction
            .try_get()
            .none_if_missing()
            .or_throw(AllotmentError::NotInitialized)
    }

    fn terms_are_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        let valid_amounts = 0..=MAX_VALUE;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && !terms.reserves.is_empty()
            && terms.reserves.iter().all(|r| valid_amounts.contains(r))
            && (1..=MAX_SEATS).contains(&terms.seats)
            && valid_amounts.contains(&terms.fee)
            && valid_amounts.contains(&terms.bond)
            && get_block_timepoint() < terms.commit_end
            && terms.commit_end < terms.reveal_end
    }

    fn sealed_seat(&self, terms: &Terms, seat: u32) -> Option<Seat> {
        ensure(seat < terms.seats, AllotmentError::NoSuchSeat);
        self.seats.at(seat).try_get().none_if_missing()
    }

    fn revealed_bid(&self, seat: u32) -> Option<Bid> {
        self.bids.at(seat).try_get().none_if_missing()
    }

    // Solve for the bids revealed so far.
    fn tally(&self, terms: &Terms) -> Outcome {
        let mut seats = Vec::new();
        let mut bids = Vec::new();
        for seat in 0..terms.seats {
            if let Some(bid) = self.revealed_bid(seat) {
                seats.push(seat);
                bids.push(bid);
            }
        }
        let solution = solve::solve(&bids, &terms.reserves);
        let wins: Vec<Win> = solution
            .awards
            .iter()
            .map(|award| {
                let seat = seats[award.bid_index];
                let bid = bids[award.bid_index];
                Win {
                    seat,
                    bidder: self.seats.at(seat).get().bidder,
                    bundle: bid.bundle,
                    value: bid.value,
                    price: award.price,
                }
            })
            .collect();

        let sealed = self.sealed.get() as u32;
        let revealed = bids.len() as u32;
        let bond_share = if revealed == 0 {
            0
        } else {
            terms.bond * i128::from(sealed - revealed) / i128::from(revealed)
        };
        Outcome {
            revenue: wins.iter().map(|win| win.price).sum(),
            wins: VecM(wins),
            welfare: solution.welfare,
            sealed,
            revealed,
            bond_share,
        }
    }
}

#[contract(
    throws(AllotmentError, thruput_erc20_if::ERC20Error),
    emits(Sealed, Revealed, Closed, Claimed)
)]
impl Allotment {
    /// Start an auction, sold by the caller, in the transaction that deploys the contract.
    /// Reserves, the fee and the bond are 0 to [`MAX_VALUE`]; sealing ends after this block.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.auction.try_get().none_if_missing().is_none(),
            AllotmentError::AlreadyInitialized,
        );
        ensure(Self::terms_are_valid(&terms), AllotmentError::InvalidTerms);
        self.sealed.set(0);
        self.auction.set_exclusive(&Auction {
            seller: get_caller(),
            terms,
        });
    }

    /// Take `seat` and seal a bid in it, taking `deposit` from the caller on an allowance. A bid
    /// may be worth at most the deposit less the fee.
    pub fn seal(&mut self, seat: u32, commitment: SHA256Hash, deposit: i128) {
        let Auction { terms, .. } = self.require_auction();
        ensure(
            get_block_timepoint() < terms.commit_end,
            AllotmentError::SealingClosed,
        );
        ensure(
            self.sealed_seat(&terms, seat).is_none(),
            AllotmentError::SeatTaken,
        );
        ensure(
            (terms.fee + terms.bond..=MAX_DEPOSIT).contains(&deposit),
            AllotmentError::BadDeposit,
        );
        let bidder = get_caller();
        terms
            .currency
            .client()
            .transfer_from(&bidder, &get_current_address(), deposit);

        // Exclusive: a seal sent twice in one block writes equal values, which would merge and
        // take the deposit twice.
        self.seats.at_mut(seat).set_exclusive(&Seat {
            bidder,
            commitment,
            deposit,
        });
        self.sealed.inc(1);
        log_event(&Sealed {
            seat,
            bidder,
            deposit,
        });
    }

    /// Reveal the bid sealed in `seat`. Anyone who knows the salt may reveal it.
    pub fn reveal(&mut self, seat: u32, bid: Bid, salt: SHA256Hash) {
        let Auction { terms, .. } = self.require_auction();
        let now = get_block_timepoint();
        ensure(
            terms.commit_end <= now && now < terms.reveal_end,
            AllotmentError::NotRevealing,
        );
        let taken = self
            .sealed_seat(&terms, seat)
            .or_throw(AllotmentError::EmptySeat);
        ensure(
            self.revealed_bid(seat).is_none(),
            AllotmentError::AlreadyRevealed,
        );
        ensure(
            bid.bundle != 0
                && bid.bundle >> terms.reserves.len() == 0
                && (1..=MAX_VALUE).contains(&bid.value),
            AllotmentError::InvalidBid,
        );
        ensure(
            bid.value <= taken.deposit - terms.fee,
            AllotmentError::NotCovered,
        );
        let expected = commitment(&get_current_address(), seat, &taken.bidder, &bid, &salt);
        ensure(expected == taken.commitment, AllotmentError::WrongReveal);

        // Not exclusive: two reveals of one seat write the same bid, and nothing else.
        self.bids.at_mut(seat).set(&bid);
        log_event(&Revealed {
            seat,
            bundle: bid.bundle,
            value: bid.value,
        });
    }

    /// Close the auction once revealing has ended, and pay the seller. Anyone may call it, with
    /// [`CLOSE_GAS`].
    pub fn close(&mut self) -> Outcome {
        let Auction { seller, terms } = self.require_auction();
        ensure(
            get_block_timepoint() >= terms.reveal_end,
            AllotmentError::StillRevealing,
        );
        ensure(
            self.outcome.try_get().none_if_missing().is_none(),
            AllotmentError::AlreadyClosed,
        );
        let outcome = self.tally(&terms);
        // Exclusive: two closes in one block write equal outcomes, which would merge and pay twice.
        self.outcome.set_exclusive(&outcome);

        // The prices, every fee, and the lost bonds the revealed seats' shares leave.
        let lost_bonds = terms.bond * i128::from(outcome.sealed - outcome.revealed);
        let to_seller = outcome.revenue + terms.fee * i128::from(outcome.sealed) + lost_bonds
            - outcome.bond_share * i128::from(outcome.revealed);
        if to_seller > 0 {
            terms.currency.client().transfer(&seller, to_seller);
        }
        log_event(&Closed {
            winners: outcome.wins.len() as u32,
            welfare: outcome.welfare,
            revenue: outcome.revenue,
        });
        outcome
    }

    /// Return what is left of `seat`'s deposit to its bidder, once closed, and return the refund.
    /// Anyone may call it.
    pub fn claim(&mut self, seat: u32) -> i128 {
        let Auction { terms, .. } = self.require_auction();
        let outcome = self
            .outcome
            .try_get()
            .none_if_missing()
            .or_throw(AllotmentError::NotClosed);
        let taken = self
            .sealed_seat(&terms, seat)
            .or_throw(AllotmentError::NothingToClaim);

        let was_revealed = self.revealed_bid(seat).is_some();
        let refund = if was_revealed {
            let price = outcome
                .wins
                .iter()
                .find(|win| win.seat == seat)
                .map_or(0, |win| win.price);
            taken.deposit - terms.fee - price + outcome.bond_share
        } else {
            taken.deposit - terms.fee - terms.bond
        };

        // Exclusive: two claims in one block would both delete the seat, and deletes merge.
        self.seats.at_mut(seat).delete_exclusive();
        if was_revealed {
            self.bids.at_mut(seat).delete_exclusive();
        }
        if refund > 0 {
            terms.currency.client().transfer(&taken.bidder, refund);
        }
        log_event(&Claimed {
            seat,
            bidder: taken.bidder,
            refund,
        });
        refund
    }

    pub fn auction(&self) -> Auction {
        self.require_auction()
    }

    /// The sealed bid in `seat`, until the seat is claimed.
    pub fn seat(&self, seat: u32) -> Option<Seat> {
        self.sealed_seat(&self.require_auction().terms, seat)
    }

    /// The bid revealed in `seat`, until the seat is claimed.
    pub fn bid(&self, seat: u32) -> Option<Bid> {
        ensure(
            seat < self.require_auction().terms.seats,
            AllotmentError::NoSuchSeat,
        );
        self.revealed_bid(seat)
    }

    /// How the auction came out, or before the close, how it would on the bids revealed so far.
    pub fn outcome(&self) -> Outcome {
        match self.outcome.try_get().none_if_missing() {
            Some(outcome) => outcome,
            None => self.tally(&self.require_auction().terms),
        }
    }

    /// Who won `lot`, once the auction has closed, or `None` if it stayed unsold.
    pub fn holder(&self, lot: u32) -> Option<ContractAddress> {
        let lots = self.require_auction().terms.reserves.len() as u32;
        ensure(lot < lots, AllotmentError::NoSuchLot);
        let outcome = self
            .outcome
            .try_get()
            .none_if_missing()
            .or_throw(AllotmentError::NotClosed);
        outcome
            .wins
            .iter()
            .find(|win| (win.bundle >> lot) & 1 == 1)
            .map(|win| win.bidder)
    }
}
