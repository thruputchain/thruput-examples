use crate::split::{self, MAX_RECIPIENTS, MIN_RECIPIENTS, PERCENT, Shares, Slice, Split};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::storage::{Array, Balance, Map, Value};
use thruput_sdk::*;

/// Who a pot is split among.
pub type Recipients = heapless::Vec<ContractAddress, MAX_RECIPIENTS>;

/// What each recipient is paid, in the order of the terms' recipients.
pub type Amounts = heapless::Vec<i128, MAX_RECIPIENTS>;

// A count for each percent a split can give a recipient, from 0 to `PERCENT`. No count tracks gifts
// that give a recipient nothing, so slot 0 is never written.
const COUNT_SLOTS: usize = PERCENT as usize + 1;

/// The rules a pot runs on. Fixed when it starts.
#[contract_type(mint = false)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// What givers give, and what the pot pays out.
    pub token: Address<ERC20Client>,
    /// Who the pot is split among: from [`MIN_RECIPIENTS`] to [`MAX_RECIPIENTS`] different
    /// addresses.
    pub recipients: Recipients,
    /// When giving ends, and the pot can be settled.
    pub closes: TimePoint,
    /// The least one gift may be, at least 1.
    pub min_gift: i128,
}

/// What one giver has given, and how they would split the pot.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gift {
    /// Everything they have given: their weight.
    pub amount: i128,
    /// How they would split the pot, which all of their weight backs.
    pub split: Split,
}

/// How a pot was paid out.
#[contract_type(mint = false)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// Everything given.
    pub pot: i128,
    /// What each recipient was paid, in the order of the terms' recipients. It adds up to `pot`.
    pub paid: Amounts,
}

/// Why a call to the pot was refused.
#[contract_exception]
pub enum PieError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a pot can run on: see `Terms`.
    InvalidTerms = 3,
    /// A split gives each recipient a whole percent, and adds up to 100.
    InvalidSplit = 4,
    /// The gift is less than the terms' `min_gift`.
    GiftTooSmall = 5,
    /// Giving has closed.
    Closed = 6,
    /// Giving is still open.
    StillOpen = 7,
    /// The pot has been settled.
    AlreadySettled = 8,
    /// The caller has given nothing, so has no split to change.
    NoGift = 9,
    /// An amount does not fit in 128 bits.
    Overflow = 10,
}

#[derive(Event, Clone, Debug)]
pub struct Given {
    #[topic]
    pub giver: ContractAddress,
    pub amount: i128,
    pub split: Split,
}

#[derive(Event, Clone, Debug)]
pub struct Resplit {
    #[topic]
    pub giver: ContractAddress,
    pub split: Split,
}

#[derive(Event, Clone, Debug)]
pub struct Settled {
    pub pot: i128,
    pub paid: Amounts,
}

/// A pot that its givers split together. Each names the split they would like, and the pot is paid
/// out by the split in [`split`], in which naming your true ideal is always your best move.
#[thruput_sdk::storage]
pub struct Pie {
    terms: Value<Terms>,
    gifts: Map<ContractAddress, Value<Gift>>,
    // For each recipient, and each percent from 1 to 100, the weight of the givers whose split
    // gives the recipient exactly that percent.
    counts: Array<Array<Balance, COUNT_SLOTS>, MAX_RECIPIENTS>,
    // For each recipient, the weight of the givers who give it anything: its counts, added up.
    backing: Array<Balance, MAX_RECIPIENTS>,
    // Everything given.
    pot: Balance,
    settlement: Value<Settlement>,
}

// A balance as the weight `split` reads. A `Balance` is never negative.
fn weight(balance: &Balance) -> u128 {
    balance.get().unsigned_abs()
}

// A payout, which is at most the pot, as a token amount.
fn to_amount(payout: U256) -> i128 {
    let payout = u128::try_from(payout).or_throw(PieError::Overflow);
    i128::try_from(payout).or_throw(PieError::Overflow)
}

// What `shares` pay each recipient out of `pot`, in whole units, by the largest remainder method:
// each exact payment rounded down, then a unit more to each of those rounding shorted most, the
// first of them on a tie, until the payments add up to the pot.
fn amounts(shares: &Shares, pot: i128) -> Amounts {
    // A payment rounded down, and what rounding left of it, over `denominator`.
    struct Payment {
        paid: i128,
        remainder: U256,
    }

    // Each share as a fraction of `denominator`, common to them all.
    let rising = shares.rising_demand.max(U256::ONE);
    let denominator = rising * U256::from_u32(PERCENT);
    let units = U256::from(pot.unsigned_abs());
    let mut payments: heapless::Vec<Payment, MAX_RECIPIENTS> = shares
        .slices
        .iter()
        .map(|slice| {
            let share = match *slice {
                Slice::Level(level) => rising * U256::from_u32(level),
                Slice::Rising(demand) => U256::from_u32(shares.spare) * U256::from(demand),
            };
            Payment {
                paid: to_amount(U256::mul_div(units, share, denominator)),
                remainder: U256::mul_mod(units, share, denominator),
            }
        })
        .collect();
    let mut rest = pot - payments.iter().map(|payment| payment.paid).sum::<i128>();
    while rest > 0 {
        let shorted = payments.iter_mut().reduce(|most, other| {
            if other.remainder > most.remainder {
                other
            } else {
                most
            }
        });
        if let Some(payment) = shorted {
            payment.paid += 1;
            payment.remainder = U256::ZERO;
        }
        rest -= 1;
    }
    payments.iter().map(|payment| payment.paid).collect()
}

impl Pie {
    fn require_terms(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(PieError::NotInitialized)
    }

    fn terms_are_valid(terms: &Terms) -> bool {
        let unset = ContractAddress::default();
        let here = get_current_address();
        let recipients = &terms.recipients;
        let distinct = recipients
            .iter()
            .enumerate()
            .all(|(k, recipient)| !recipients[..k].contains(recipient));
        let addressable = !recipients
            .iter()
            .any(|recipient| *recipient == unset || *recipient == here);
        terms.token != unset
            && terms.token != here
            && (MIN_RECIPIENTS..=MAX_RECIPIENTS).contains(&recipients.len())
            && distinct
            && addressable
            && terms.closes > get_block_timepoint()
            && terms.min_gift >= 1
    }

    fn require_open(&self) -> Terms {
        let terms = self.require_terms();
        ensure(get_block_timepoint() < terms.closes, PieError::Closed);
        terms
    }

    // Move `giver`'s weight from the split of their `old` gift, if any, to that of their `new` one.
    fn move_weight(&mut self, giver: &ContractAddress, old: Option<&Gift>, new: &Gift) {
        // Each giver takes out only what they put in, in an earlier block or this transaction, so
        // the counts stay at or above zero, and the givers in one block merge in any order.
        if let Some(old) = old {
            for (recipient, &percent) in (0..).zip(&old.split) {
                if percent > 0 {
                    self.counts
                        .at_mut(recipient)
                        .at_mut(percent)
                        .decrease(old.amount);
                    self.backing.at_mut(recipient).decrease(old.amount);
                }
            }
        }
        for (recipient, &percent) in (0..).zip(&new.split) {
            if percent > 0 {
                self.counts
                    .at_mut(recipient)
                    .at_mut(percent)
                    .increase(new.amount);
                self.backing.at_mut(recipient).increase(new.amount);
            }
        }
        // Exclusive: two gifts from one giver in one block would each take the gift before them
        // out of the counts, and if they are alike their records merge.
        self.gifts.at_mut(giver).set_exclusive(new);
    }

    // What settling the pot now would pay.
    fn reckon(&self, terms: &Terms) -> Settlement {
        // Each recipient's backing, by its number in the terms.
        let backing: heapless::Vec<u128, MAX_RECIPIENTS> = (0..)
            .zip(&terms.recipients)
            .map(|(recipient, _)| weight(&self.backing.at(recipient)))
            .collect();
        let shares = split::solve(&backing, |recipient, percent| {
            weight(&self.counts.at(recipient).at(percent))
        });
        let pot = self.pot.get();
        Settlement {
            pot,
            paid: amounts(&shares, pot),
        }
    }
}

#[contract(
    throws(PieError, thruput_erc20_if::ERC20Error),
    emits(Given, Resplit, Settled)
)]
impl Pie {
    /// Start a pot on `terms`, in the transaction that deploys the contract.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            PieError::AlreadyInitialized,
        );
        ensure(Self::terms_are_valid(&terms), PieError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    /// Give `amount` of the token, from the caller on an allowance, and back `split` with
    /// everything the caller has given, this gift and any before it.
    pub fn give(&mut self, amount: i128, split: Split) {
        let terms = self.require_open();
        ensure(
            split::is_valid(&split, terms.recipients.len()),
            PieError::InvalidSplit,
        );
        ensure(amount >= terms.min_gift, PieError::GiftTooSmall);
        let giver = get_caller();
        terms
            .token
            .client()
            .transfer_from(&giver, &get_current_address(), amount);

        let old = self.gifts.at(&giver).try_get().none_if_missing();
        let total = old
            .as_ref()
            .map_or(0, |old| old.amount)
            .checked_add(amount)
            .or_throw(PieError::Overflow);
        self.move_weight(
            &giver,
            old.as_ref(),
            &Gift {
                amount: total,
                split: split.clone(),
            },
        );
        self.pot.increase(amount);
        log_event(&Given {
            giver,
            amount,
            split,
        });
    }

    /// Back `split` instead with everything the caller has given.
    pub fn resplit(&mut self, split: Split) {
        let terms = self.require_open();
        ensure(
            split::is_valid(&split, terms.recipients.len()),
            PieError::InvalidSplit,
        );
        let giver = get_caller();
        let old = self
            .gifts
            .at(&giver)
            .try_get()
            .none_if_missing()
            .or_throw(PieError::NoGift);
        self.move_weight(
            &giver,
            Some(&old),
            &Gift {
                amount: old.amount,
                split: split.clone(),
            },
        );
        log_event(&Resplit { giver, split });
    }

    /// Pay out the pot, once giving has closed. Anyone may call it, once.
    pub fn settle(&mut self) -> Settlement {
        let terms = self.require_terms();
        ensure(get_block_timepoint() >= terms.closes, PieError::StillOpen);
        // The lock below holds against other transactions; this, against a second call in this one.
        ensure(
            self.settlement.try_get().none_if_missing().is_none(),
            PieError::AlreadySettled,
        );
        let settlement = self.reckon(&terms);
        // Exclusive: two settlements in one block would each find the pot unpaid, and pay it twice.
        self.settlement.set_exclusive(&settlement);
        let token = terms.token.client();
        for (recipient, &amount) in terms.recipients.iter().zip(&settlement.paid) {
            if amount > 0 {
                token.transfer(recipient, amount);
            }
        }
        log_event(&Settled {
            pot: settlement.pot,
            paid: settlement.paid.clone(),
        });
        settlement
    }

    pub fn terms(&self) -> Terms {
        self.require_terms()
    }

    /// What `giver` has given, and the split they back.
    pub fn gift_of(&self, giver: ContractAddress) -> Option<Gift> {
        self.gifts.at(&giver).try_get().none_if_missing()
    }

    /// Everything given.
    pub fn pot(&self) -> i128 {
        self.pot.get()
    }

    /// What settling now would pay each recipient, on the gifts as this block started.
    pub fn quote(&self) -> Settlement {
        let terms = self.require_terms();
        self.reckon(&terms)
    }

    /// How the pot was paid out, once it has been.
    pub fn settlement(&self) -> Option<Settlement> {
        self.settlement.try_get().none_if_missing()
    }
}
