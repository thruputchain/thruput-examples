//! A Secret Santa draw that nobody runs.
//!
//! An organizer names the invitees and leaves. Each member who joins learns whom they give to, and
//! nothing else, and neither the organizer nor the chain learns who gives to whom. (What members
//! who compare notes can learn is in the README.)
//!
//! The draw is an anonymous broadcast ([`dcnet`]). Each member makes up a *pseudonym*, a Ristretto255
//! public key, and the members publish their pseudonyms together, so that everyone sees the list
//! and nobody sees who put which one on it. Sorted, the list is a circle: the pseudonym at each
//! place gives to the one after it, and the last gives to the first. A member finds their own
//! pseudonym, and so whom they give to -- but only as a pseudonym. To tell their Santa who they
//! are, each member writes a sealed *letter* to every place on the circle; only the letter to
//! their own Santa's place is real, and only that Santa can open it.
//!
//! A run of the draw goes:
//!
//! 1. **Keying.** Each member posts a fresh exchange key, and a commitment to their pseudonym.
//! 2. **Mixing.** Each member posts the powers of their pseudonym, masked with pads they share with
//!    every other member. The contract adds the posts up, in counters that concurrent transactions
//!    only increase, so every member can post in the same block. The pads cancel in the totals,
//!    which leave the power sums of the pseudonyms.
//! 3. **Decoding.** Anyone solves the power sums for the pseudonyms off chain, and posts them. The
//!    contract checks them against the sums.
//! 4. **Accepting.** Each member checks that their own pseudonym is on the circle, and accepts it.
//!    Once every member has, the draw is made. The sums alone cannot be trusted: the last member
//!    to mix sees everyone else's total, and could post whatever makes the sums solve to a circle
//!    of their choosing.
//!
//! A member who does not mix holds the run up; a member who posts something other than the powers
//! of one pseudonym (a *jammer*) makes the sums unsolvable, or solve to a circle someone does not
//! accept. Either way the run fails, and is restarted without whoever failed it, who forfeits their
//! bond:
//!
//! 5. **Revealing.** If nobody decodes the run, or not everyone accepts it, each member reveals
//!    their exchange secret and pseudonym, and the contract checks that member's post. The jammer
//!    cannot reveal. If every post opens, the circle held everyone, and whoever refused it is the
//!    one at fault. Revealing unmasks the run, which is why a revealed run is never drawn: the next
//!    run starts afresh.
//!
//! Each member puts up a bond, and gets it back once they have sent their letters (or the draw is
//! called off). Bonds forfeited by members who failed a run stay in the contract: paying them to
//! anyone would pay that person to see a run fail.

use alloc::vec::Vec;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_COMPRESSED;
use curve25519_dalek::scalar::Scalar;
use dcnet::{LIMBS, Peer};
use thruput_erc20_if::{ERC20Client, ERC20Error};
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Balance, Map, Value};
use thruput_sdk::*;

/// The most members a draw can have. Every member posts a value for every member, so a post grows
/// with the draw, and checking a revealed post grows with its square.
pub const MAX_MEMBERS: u32 = 16;

/// The fewest members a run needs. With three, a member who learns whom they give to knows who
/// gives to them too: the one left.
pub const MIN_MEMBERS: u32 = 4;

/// How many runs a draw may take before it is called off. Each failed run is a fresh start, and
/// costs whoever failed it their bond, but a run nobody decodes costs nobody anything; this bounds
/// those.
pub const MAX_RUNS: u32 = 8;

/// The longest a phase may last.
pub const MAX_WINDOW: TimeSpan = TimeSpan::from_days(30);

/// The standard generator.
pub const BASEPOINT: Point = RISTRETTO_BASEPOINT_COMPRESSED.0;

const SEATS: usize = MAX_MEMBERS as usize;

// When each phase's window closes, in windows from the run's start. A phase may end early, but
// never later than this. Revealing lasts one window from whenever it opens.
const KEYING_CLOSES: u64 = 1;
const MIXING_CLOSES: u64 = 2;
const DECODING_CLOSES: u64 = 3;
const ACCEPTING_CLOSES: u64 = 4;

/// A compressed Ristretto255 point. A pseudonym is also a scalar: see [`dcnet`].
pub type Point = [u8; 32];

/// Thirty-two opaque bytes: a scalar's canonical little-endian encoding, a hash, or a salt.
pub type Bytes32 = [u8; 32];

/// Pseudonyms: a decoded circle, sorted.
pub type Points = VecM<Point, MAX_MEMBERS>;
/// Scalars, one for each member of a run: a member's masked post, or the run's power sums.
pub type Scalars = VecM<Bytes32, MAX_MEMBERS>;
/// The accounts a draw seats, in seat order.
pub type Invitees = VecM<ContractAddress, MAX_MEMBERS>;
/// The members of a run, in seat order.
pub type Members = VecM<Member, MAX_MEMBERS>;
/// A member's letters, one to each place on the circle, in order.
pub type Letters = VecM<Sealed, MAX_MEMBERS>;

/// What a phase of a run is for. Each lasts the draw's window, and some end early.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Invitees join, paying the bond. Ends when the first run starts.
    Joining = 0,
    /// Members post a fresh exchange key and a commitment to their pseudonym. Ends early once
    /// every member has.
    Keying = 1,
    /// Members who posted keys post their masked powers. Ends early once every one of them has.
    Mixing = 2,
    /// Anyone posts the pseudonyms that the sums solve to.
    Decoding = 3,
    /// Each member who finds their pseudonym on the decoded circle accepts it. Ends early once
    /// every member has: the draw is made.
    Accepting = 4,
    /// Nobody decoded the run, or not everyone accepted it: members reveal their secrets, so
    /// whoever spoiled it stands out.
    Revealing = 5,
    /// The run cannot finish. Anyone may restart it, without whoever held it up.
    Stalled = 6,
    /// The draw is made. Members send their letters, then take back their bonds.
    Drawn = 7,
    /// Too few members are left, or too many runs failed. Members take back their bonds.
    Canceled = 8,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Open = 0,
    /// A circle with the run's power sums was posted, for the members to accept.
    Decoded = 1,
    Canceled = 2,
}

/// The current run. Every phase is timed from its start.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// From 1.
    pub number: u32,
    /// When its Keying phase opens. The first run starts when joining closes.
    pub start: TimePoint,
    pub outcome: Outcome,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// In native tokens, refunded once a member has sent their letters.
    pub bond: u64,
    /// How long each phase lasts.
    pub window: TimeSpan,
    /// How many were invited.
    pub seats: u32,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Invited = 0,
    Joined = 1,
    /// Failed a run, and forfeited the bond.
    Ejected = 2,
    /// Took the bond back.
    Refunded = 3,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    pub account: ContractAddress,
    pub status: Status,
}

/// What a member posts in the Keying phase.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys {
    /// A fresh Ristretto255 public key, for this run only. Each pair of members derives its pads
    /// from the Diffie–Hellman secret of their two keys.
    pub exchange: Point,
    /// [`commitment`] to the member's pseudonym, opened only if the run is revealed.
    pub commitment: Bytes32,
}

/// A member of the current run, as clients need them to compute their pads: a seat, and the
/// exchange key posted for it. A member finds their own seat by their account, with
/// [`seat_of`](SecretSanta::seat_of), not by this key: two seats can post the same one.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub seat: u32,
    pub exchange: Point,
}

/// A letter to whoever holds one place on the circle, sealed so that only they can read it.
/// The contract does not read it.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sealed {
    /// The sender's one-time Ristretto255 public key for this letter.
    pub ephemeral: Point,
    /// The letter, encrypted to the Diffie–Hellman secret of `ephemeral` and the place's
    /// pseudonym. A real letter and a decoy look alike.
    pub body: [u8; 128],
}

/// A member's letter to the place `to` on the circle.
#[derive(Event, Clone, Debug)]
pub struct Letter {
    #[topic]
    pub from: ContractAddress,
    #[topic]
    pub to: u32,
    pub sealed: Sealed,
}

#[contract_exception]
pub enum SantaError {
    /// `initialize` was called twice.
    AlreadyInitialized = 1,
    /// Fewer than four invitees or more than sixteen, an invitee twice, or a window of zero or
    /// longer than thirty days.
    BadSetup = 2,
    /// The caller has no seat, or no longer a place in the draw.
    NotInvited = 3,
    /// Not now: see [`Phase`].
    WrongPhase = 4,
    /// The caller has already done this.
    AlreadyDone = 5,
    /// The caller did not post keys in this run, so has no part in it.
    NotInRun = 6,
    /// One value for each member of the run, or one letter for each place, is expected.
    WrongLength = 7,
    /// Not a scalar, or not a point.
    BadEncoding = 8,
    /// Pseudonyms are posted in ascending order of their encodings, with no repeats.
    NotSorted = 9,
    /// The pseudonyms do not have the run's power sums, or a revealed secret does not open the
    /// member's keys and post.
    Mismatch = 10,
    /// Another member revealed the same pseudonym first.
    Duplicate = 11,
    /// A member of the draw sends their letters before taking back their bond.
    LettersFirst = 12,
}

#[thruput_sdk::storage]
pub struct SecretSanta {
    config: Value<Config>,
    run: Value<Run>,
    seats: Array<Value<Seat>, SEATS>,
    seat_of: Map<ContractAddress, Value<u32>>,
    // Members who have joined and not been ejected. Joins only add to it.
    active: Balance,

    // Per run. Each member writes only their own seat's slots, and writes them exclusively, so a
    // member's second post in a block cannot land beside the first. The counts and sums are only
    // ever increased, so the posts of different members merge.
    keys: Map<u32, Array<Value<Keys>, SEATS>>,
    keyed: Map<u32, Balance>,
    posts: Map<u32, Array<Value<Scalars>, SEATS>>,
    mixed: Map<u32, Balance>,
    // A run's power sums, slot by slot, limb by limb.
    sums: Map<u32, Array<Array<Balance, LIMBS>, SEATS>>,
    accepts: Map<u32, Array<Value<bool>, SEATS>>,
    accepted: Map<u32, Balance>,
    revealed: Map<u32, Array<Value<Point>, SEATS>>,
    // Who revealed each pseudonym, so that two members cannot both claim one.
    claimed: Map<u32, Map<Point, Value<u32>>>,

    // The sorted pseudonyms, once decoded: the circle.
    circles: Map<u32, Value<Points>>,
    letters_sent: Array<Value<bool>, SEATS>,
}

#[contract(throws(SantaError, ERC20Error), emits(Letter))]
impl SecretSanta {
    /// Seat the invitees, in order. Each pays `bond` native tokens to join, within `window`; then
    /// the first run starts, and each of its phases lasts `window` too. Call once, in the
    /// deployment transaction.
    pub fn initialize(&mut self, invitees: Invitees, bond: u64, window: TimeSpan) {
        ensure(
            self.config.try_get().none_if_missing().is_none(),
            SantaError::AlreadyInitialized,
        );
        let count = invitees.len() as u32;
        ensure(
            (MIN_MEMBERS..=MAX_MEMBERS).contains(&count)
                && window > TimeSpan::ZERO
                && window <= MAX_WINDOW,
            SantaError::BadSetup,
        );
        for (seat, account) in invitees.iter().enumerate() {
            let mut slot = self.seat_of.at_mut(account);
            ensure(
                slot.try_get().none_if_missing().is_none(),
                SantaError::BadSetup,
            );
            slot.set_exclusive(&(seat as u32));
            self.seats.at_mut(seat as u32).set_exclusive(&Seat {
                account: *account,
                status: Status::Invited,
            });
        }
        self.config.set_exclusive(&Config {
            bond,
            window,
            seats: count,
        });
        self.run.set_exclusive(&Run {
            number: 1,
            start: block::get_block_timepoint() + window,
            outcome: Outcome::Open,
        });
    }

    /// Take a seat, paying the bond from an allowance granted to this contract.
    pub fn join(&mut self) {
        ensure(self.phase() == Phase::Joining, SantaError::WrongPhase);
        let (seat, mut record) = self.caller_seat();
        ensure(record.status == Status::Invited, SantaError::AlreadyDone);

        let bond = self.config.get().bond;
        if bond > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &get_caller(),
                &get_current_address(),
                i128::from(bond),
            );
        }
        record.status = Status::Joined;
        self.seats.at_mut(seat).set_exclusive(&record);
        self.active.lazy_increase(1);
    }

    /// Post this run's exchange key, and a [`commitment`] to a fresh pseudonym.
    ///
    /// Reads no count, so the members' posts merge: a member who has not posted yet is proof that
    /// not everyone has, and the Keying phase is open until the window ends.
    pub fn post_keys(&mut self, keys: Keys) {
        let run = self.open_run();
        let now = block::get_block_timepoint();
        ensure(
            run.start <= now && now < self.deadline(&run, KEYING_CLOSES),
            SantaError::WrongPhase,
        );
        let (seat, record) = self.caller_seat();
        ensure(record.status == Status::Joined, SantaError::NotInvited);
        ensure(is_point(&keys.exchange), SantaError::BadEncoding);

        ensure(!self.has_keys(run.number, seat), SantaError::AlreadyDone);
        self.keys
            .at_mut(&run.number)
            .at_mut(seat)
            .set_exclusive(&keys);
        self.keyed.at_mut(&run.number).lazy_increase(1);
    }

    /// Post the masked powers of this member's pseudonym: `values[k - 1]` is the pseudonym to
    /// the `k`-th power, plus this member's mask for slot `k` (see [`dcnet::contribution`]). One
    /// value for each member of the run, in the order [`members`](Self::members) lists them.
    ///
    /// Adds each value, limb by limb, to the run's sums, without reading them; so every member of
    /// the run can mix in the same block.
    pub fn mix(&mut self, values: Scalars) {
        let run = self.open_run();
        let now = block::get_block_timepoint();
        let keyed = self.keyed_count(run.number);
        // Keys are closed, and the run is big enough; and the mixing window is open. Like
        // `post_keys`, this reads no count that mixing changes.
        ensure(
            (keyed == self.active_count() || now >= self.deadline(&run, KEYING_CLOSES))
                && keyed >= MIN_MEMBERS
                && now < self.deadline(&run, MIXING_CLOSES),
            SantaError::WrongPhase,
        );
        let seat = self.caller_in_run(run.number);
        ensure(values.len() as u32 == keyed, SantaError::WrongLength);
        let mut scalars = Vec::with_capacity(values.len());
        for value in values.iter() {
            scalars.push(scalar(value).or_throw(SantaError::BadEncoding));
        }

        ensure(!self.has_posted(run.number, seat), SantaError::AlreadyDone);
        self.posts
            .at_mut(&run.number)
            .at_mut(seat)
            .set_exclusive(&values);

        let mut sums = self.sums.at_mut(&run.number);
        for (slot, value) in scalars.iter().enumerate() {
            let mut limbs = sums.at_mut(slot as u32);
            for (limb, amount) in dcnet::split(value).into_iter().enumerate() {
                limbs.at_mut(limb as u32).lazy_increase(amount as i128);
            }
        }
        drop(sums);
        self.mixed.at_mut(&run.number).lazy_increase(1);
    }

    /// Post the pseudonyms of the run, sorted by their encodings, ascending. Anyone may: the
    /// contract checks that they are points with the run's power sums, and no other set of
    /// pseudonyms has those. The members then accept them.
    pub fn decode(&mut self, pseudonyms: Points) {
        ensure(self.phase() == Phase::Decoding, SantaError::WrongPhase);
        let mut run = self.run.get();
        let keyed = self.keyed_count(run.number);
        ensure(pseudonyms.len() as u32 == keyed, SantaError::WrongLength);
        ensure(
            pseudonyms.windows(2).all(|pair| pair[0] < pair[1]),
            SantaError::NotSorted,
        );
        let mut messages = Vec::with_capacity(pseudonyms.len());
        for pseudonym in pseudonyms.iter() {
            messages.push(scalar(pseudonym).or_throw(SantaError::BadEncoding));
        }
        ensure(all_points(&pseudonyms), SantaError::BadEncoding);
        ensure(
            dcnet::sums_match(&messages, &self.sums_of(run.number, keyed)),
            SantaError::Mismatch,
        );

        self.circles.at_mut(&run.number).set_exclusive(&pseudonyms);
        run.outcome = Outcome::Decoded;
        self.run.set_exclusive(&run);
    }

    /// Accept the decoded circle. A member's wallet accepts only a circle with the member's own
    /// pseudonym on it. Once every member of the run has accepted, the draw is made.
    ///
    /// Reads no count, so the members' accepts merge, as their posts do.
    pub fn accept(&mut self) {
        let run = self.run.get();
        ensure(
            run.outcome == Outcome::Decoded
                && block::get_block_timepoint() < self.deadline(&run, ACCEPTING_CLOSES),
            SantaError::WrongPhase,
        );
        let seat = self.caller_in_run(run.number);
        ensure(
            !self.has_accepted(run.number, seat),
            SantaError::AlreadyDone,
        );
        self.accepts
            .at_mut(&run.number)
            .at_mut(seat)
            .set_exclusive(&true);
        self.accepted.at_mut(&run.number).lazy_increase(1);
    }

    /// Reveal this run's exchange `secret`, and the `pseudonym` and `salt` the member committed
    /// to, so the contract can check this member's post. A member who cannot is ejected when the
    /// run restarts. Revealing unmasks the run, which is why only an undecoded one is revealed.
    pub fn reveal(&mut self, secret: Bytes32, pseudonym: Point, salt: Bytes32) {
        ensure(self.phase() == Phase::Revealing, SantaError::WrongPhase);
        let run = self.run.get();
        let seat = self.caller_in_run(run.number);
        let keys = self.keys.at(&run.number).at(seat).get();
        ensure(
            !self.has_revealed(run.number, seat),
            SantaError::AlreadyDone,
        );

        let exchange_secret = scalar(&secret).or_throw(SantaError::BadEncoding);
        let message = scalar(&pseudonym).or_throw(SantaError::BadEncoding);
        ensure(is_point(&pseudonym), SantaError::BadEncoding);
        ensure(
            multiply(&exchange_secret, &BASEPOINT) == Some(keys.exchange)
                && commitment(
                    &sha256,
                    &get_current_address(),
                    run.number,
                    &get_caller(),
                    &pseudonym,
                    &salt,
                ) == keys.commitment,
            SantaError::Mismatch,
        );

        // The pads this member shares with every other member of the run, recomputed from its
        // secret and their public keys. Of each pair, the member with the lower seat adds.
        let mut peers = Vec::new();
        for member in self.members_of(run.number).iter() {
            if member.seat != seat {
                peers.push(Peer {
                    shared: multiply(&exchange_secret, &member.exchange)
                        .or_throw(SantaError::BadEncoding),
                    adds: seat < member.seat,
                });
            }
        }
        let mut posted = Vec::new();
        for value in self.posts.at(&run.number).at(seat).get().iter() {
            posted.push(scalar(value).or_throw(SantaError::BadEncoding));
        }
        ensure(
            dcnet::is_contribution(
                &sha256,
                &session(&sha256, &get_current_address(), run.number),
                message,
                &posted,
                &peers,
            ),
            SantaError::Mismatch,
        );

        // First to reveal a pseudonym keeps it. The claim is written exclusively, so two members
        // revealing one pseudonym in the same block cannot both land.
        ensure(
            self.claimed
                .at(&run.number)
                .at(&pseudonym)
                .try_get()
                .none_if_missing()
                .is_none(),
            SantaError::Duplicate,
        );
        self.claimed
            .at_mut(&run.number)
            .at_mut(&pseudonym)
            .set_exclusive(&seat);
        self.revealed
            .at_mut(&run.number)
            .at_mut(seat)
            .set_exclusive(&pseudonym);
    }

    /// Restart a stalled run, ejecting the members who held it up: in a run that stalled while
    /// mixing, those who posted keys but did not mix; in one that stalled after revealing, those
    /// who did not reveal; and, if everyone revealed a circle that was decoded, those who did not
    /// accept it, since it held every member's pseudonym. They forfeit their bonds. The draw is
    /// called off instead if the run's keys closed with too few members, if too few are left, or
    /// if too many runs are gone. Anyone may call this.
    pub fn restart(&mut self) {
        ensure(self.phase() == Phase::Stalled, SantaError::WrongPhase);
        let mut run = self.run.get();
        let keyed = self.keyed_count(run.number);
        let mixed = self.mixed_count(run.number);

        let members = self.members_of(run.number);
        let everyone_revealed = members
            .iter()
            .all(|member| self.has_revealed(run.number, member.seat));
        if keyed >= MIN_MEMBERS {
            for member in members.iter() {
                let failed = if mixed < keyed {
                    !self.has_posted(run.number, member.seat)
                } else if everyone_revealed && run.outcome == Outcome::Decoded {
                    !self.has_accepted(run.number, member.seat)
                } else {
                    !self.has_revealed(run.number, member.seat)
                };
                if failed {
                    let mut record = self.seats.at(member.seat).get();
                    record.status = Status::Ejected;
                    self.seats.at_mut(member.seat).set_exclusive(&record);
                    self.active.decrease(1);
                }
            }
        }

        // A run whose keys closed with too few members ejects nobody, and another would most
        // likely find the same few, so it calls the draw off rather than keep the bonds waiting.
        if keyed < MIN_MEMBERS || self.active_count() < MIN_MEMBERS || run.number >= MAX_RUNS {
            run.outcome = Outcome::Canceled;
        } else {
            run = Run {
                number: run.number + 1,
                start: block::get_block_timepoint(),
                outcome: Outcome::Open,
            };
        }
        self.run.set_exclusive(&run);
    }

    /// Send a letter to every place on the circle, in order: one to the caller's Santa, the
    /// place just before the caller's own, and decoys to the rest. Each is logged as a
    /// [`Letter`] event.
    ///
    /// The contract cannot tell a real letter from a decoy, so it cannot check that one is real.
    /// A member who sends only decoys keeps nobody but themselves from a gift: their Santa
    /// cannot tell who they are.
    pub fn send_letters(&mut self, letters: Letters) {
        ensure(self.phase() == Phase::Drawn, SantaError::WrongPhase);
        let run = self.run.get();
        let seat = self.caller_in_run(run.number);
        ensure(
            self.letters_sent.at(seat).try_get().none_if_missing() != Some(true),
            SantaError::AlreadyDone,
        );
        ensure(
            letters.len() == self.circles.at(&run.number).get().len(),
            SantaError::WrongLength,
        );
        let from = get_caller();
        for (to, sealed) in letters.iter().enumerate() {
            log_event(&Letter {
                from,
                to: to as u32,
                sealed: *sealed,
            });
        }
        self.letters_sent.at_mut(seat).set_exclusive(&true);
    }

    /// Take back the bond: once the draw is made, after sending letters (a member who was not in
    /// the final run has none to send); or once it is called off.
    pub fn withdraw(&mut self) {
        let phase = self.phase();
        ensure(
            phase == Phase::Drawn || phase == Phase::Canceled,
            SantaError::WrongPhase,
        );
        let (seat, mut record) = self.caller_seat();
        ensure(record.status == Status::Joined, SantaError::NotInvited);
        if phase == Phase::Drawn {
            let run = self.run.get().number;
            let in_draw = self.has_keys(run, seat);
            let sent = self.letters_sent.at(seat).try_get().none_if_missing() == Some(true);
            ensure(!in_draw || sent, SantaError::LettersFirst);
        }

        record.status = Status::Refunded;
        self.seats.at_mut(seat).set_exclusive(&record);
        let bond = self.config.get().bond;
        if bond > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&get_caller(), i128::from(bond));
        }
    }

    /// The phase the draw is in.
    pub fn phase(&self) -> Phase {
        let run = self.run.get();
        match run.outcome {
            Outcome::Canceled => return Phase::Canceled,
            // Every member accepted the circle: the draw is made. Checked first, so that the calls
            // made once it is drawn read only the two counts.
            Outcome::Decoded if self.accepted_count(run.number) == self.keyed_count(run.number) => {
                return Phase::Drawn;
            }
            _ => {}
        }
        let now = block::get_block_timepoint();
        if now < run.start {
            return Phase::Joining;
        }
        let keyed = self.keyed_count(run.number);
        if keyed < self.active_count() && now < self.deadline(&run, KEYING_CLOSES) {
            return Phase::Keying;
        }
        if keyed < MIN_MEMBERS {
            return Phase::Stalled;
        }
        let mixed = self.mixed_count(run.number);
        if mixed < keyed {
            return if now < self.deadline(&run, MIXING_CLOSES) {
                Phase::Mixing
            } else {
                Phase::Stalled
            };
        }
        // A decoded run waits for every member's accept; an undecoded one, for a decoding. Either
        // way, when its window closes, the run is revealed.
        let (waiting, closes) = if run.outcome == Outcome::Decoded {
            (Phase::Accepting, ACCEPTING_CLOSES)
        } else {
            (Phase::Decoding, DECODING_CLOSES)
        };
        let reveal_from = self.deadline(&run, closes);
        if now < reveal_from {
            waiting
        } else if now < reveal_from + self.window() {
            Phase::Revealing
        } else {
            Phase::Stalled
        }
    }

    pub fn config(&self) -> Config {
        self.config.get()
    }

    pub fn run(&self) -> Run {
        self.run.get()
    }

    /// An invitee's seat. A wallet posts as its own seat: two members can post the same
    /// exchange key, so a key does not identify a seat.
    pub fn seat_of(&self, account: ContractAddress) -> Option<u32> {
        self.seat_of.at(&account).try_get().none_if_missing()
    }

    pub fn seat(&self, seat: u32) -> Option<Seat> {
        if seat >= MAX_MEMBERS {
            return None;
        }
        self.seats.at(seat).try_get().none_if_missing()
    }

    /// The members of the current run, by seat: those who posted keys.
    pub fn members(&self) -> Members {
        self.members_of(self.run.get().number)
    }

    /// The current run's power sums, as scalars: what [`decode`](Self::decode) checks against,
    /// and what a client solves. Complete once every member has mixed.
    pub fn sums(&self) -> Scalars {
        let run = self.run.get().number;
        let sums: Vec<Bytes32> = self
            .sums_of(run, self.keyed_count(run))
            .iter()
            .map(Scalar::to_bytes)
            .collect();
        Scalars::try_from(sums).unwrap_or_default()
    }

    /// The current run's circle, once decoded: the pseudonyms, sorted. Each gives to the next, and
    /// the last to the first.
    pub fn circle(&self) -> Points {
        self.circles
            .at(&self.run.get().number)
            .try_get()
            .none_if_missing()
            .unwrap_or_default()
    }
}

impl SecretSanta {
    fn window(&self) -> TimeSpan {
        self.config.get().window
    }

    // `windows` windows after `run` started: when a phase's window closes.
    fn deadline(&self, run: &Run, windows: u64) -> TimePoint {
        run.start + self.window() * windows
    }

    fn open_run(&self) -> Run {
        let run = self.run.get();
        ensure(run.outcome == Outcome::Open, SantaError::WrongPhase);
        run
    }

    fn active_count(&self) -> u32 {
        self.active.get() as u32
    }

    fn keyed_count(&self, run: u32) -> u32 {
        self.keyed.at(&run).get() as u32
    }

    fn mixed_count(&self, run: u32) -> u32 {
        self.mixed.at(&run).get() as u32
    }

    fn accepted_count(&self, run: u32) -> u32 {
        self.accepted.at(&run).get() as u32
    }

    // Whether `seat` has posted keys in `run`, and so is a member of it.
    fn has_keys(&self, run: u32, seat: u32) -> bool {
        self.keys
            .at(&run)
            .at(seat)
            .try_get()
            .none_if_missing()
            .is_some()
    }

    fn has_posted(&self, run: u32, seat: u32) -> bool {
        self.posts
            .at(&run)
            .at(seat)
            .try_get()
            .none_if_missing()
            .is_some()
    }

    fn has_accepted(&self, run: u32, seat: u32) -> bool {
        self.accepts
            .at(&run)
            .at(seat)
            .try_get()
            .none_if_missing()
            .is_some()
    }

    fn has_revealed(&self, run: u32, seat: u32) -> bool {
        self.revealed
            .at(&run)
            .at(seat)
            .try_get()
            .none_if_missing()
            .is_some()
    }

    fn caller_seat(&self) -> (u32, Seat) {
        let seat = self
            .seat_of
            .at(&get_caller())
            .try_get()
            .none_if_missing()
            .or_throw(SantaError::NotInvited);
        (seat, self.seats.at(seat).get())
    }

    // The caller's seat, if they posted keys in `run`.
    fn caller_in_run(&self, run: u32) -> u32 {
        let (seat, _) = self.caller_seat();
        ensure(self.has_keys(run, seat), SantaError::NotInRun);
        seat
    }

    fn members_of(&self, run: u32) -> Members {
        let seats = self.config.get().seats;
        let mut members = Vec::new();
        for seat in 0..seats {
            if let Some(keys) = self.keys.at(&run).at(seat).try_get().none_if_missing() {
                members.push(Member {
                    seat,
                    exchange: keys.exchange,
                });
            }
        }
        // At most one member a seat, and at most `MAX_MEMBERS` seats.
        Members::try_from(members).unwrap_or_default()
    }

    fn sums_of(&self, run: u32, n: u32) -> Vec<Scalar> {
        let sums = self.sums.at(&run);
        (0..n)
            .map(|slot| {
                let limbs = sums.at(slot);
                dcnet::join(core::array::from_fn(|limb| {
                    limbs.at(limb as u32).get() as u128
                }))
            })
            .collect()
    }
}

fn sha256(data: &[u8]) -> [u8; 32] {
    crypto::sha256(data).into_inner()
}

/// The commitment a member posts to their pseudonym, with a random `salt` so that it hides it.
///
/// Bound to the draw, the run and the member, so that only the member who posted it can open it:
/// another member who copied it could otherwise watch for its opening in a reveal, and race to
/// claim the pseudonym first.
pub fn commitment(
    hash: &impl Fn(&[u8]) -> [u8; 32],
    draw: &ContractAddress,
    run: u32,
    member: &ContractAddress,
    pseudonym: &Point,
    salt: &Bytes32,
) -> Bytes32 {
    hash(
        &[
            *b"thruput.example.santa.commit.v1\0",
            draw.into_inner(),
            run_bytes(run),
            member.into_inner(),
            *pseudonym,
            *salt,
        ]
        .concat(),
    )
}

/// What a run's pads are derived for, so that no two runs, and no two draws, share a pad.
pub fn session(hash: &impl Fn(&[u8]) -> [u8; 32], draw: &ContractAddress, run: u32) -> Bytes32 {
    hash(
        &[
            *b"thruput.example.santa.session.v1",
            draw.into_inner(),
            run_bytes(run),
        ]
        .concat(),
    )
}

// A run number, widened to a 32-byte field of the hash inputs above.
fn run_bytes(run: u32) -> Bytes32 {
    let mut bytes = [0u8; 32];
    bytes[..4].copy_from_slice(&run.to_le_bytes());
    bytes
}

// A scalar's canonical encoding.
fn scalar(bytes: &Bytes32) -> Option<Scalar> {
    Scalar::from_canonical_bytes(*bytes).into()
}

// `k·point`, if `point` is a point.
fn multiply(k: &Scalar, point: &Point) -> Option<Point> {
    let mut term = [0u8; 64];
    term[..32].copy_from_slice(k.as_bytes());
    term[32..].copy_from_slice(point);
    msm(&term)
}

// Whether `point` is a point: the runtime validates every term of an MSM.
fn is_point(point: &Point) -> bool {
    multiply(&Scalar::ONE, point).is_some()
}

// Whether every one of `points` is a point: one MSM validates them all.
fn all_points(points: &[Point]) -> bool {
    let mut terms = Vec::with_capacity(64 * points.len());
    for point in points {
        terms.extend_from_slice(Scalar::ONE.as_bytes());
        terms.extend_from_slice(point);
    }
    msm(&terms).is_some()
}

// The runtime validates every term, and refuses a bad one as invalid input.
fn msm(terms: &[u8]) -> Option<Point> {
    match crypto::ristretto255_msm(terms) {
        Err(error) if error.is_invalid_input() => None,
        result => Some(
            result
                .or_syscall_throw(sys::SyscallNo::kRistretto255Msm)
                .into_inner(),
        ),
    }
}
