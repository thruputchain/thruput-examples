use erc20::{ERC20Client, ERC20MetadataClient};
use footnote::bridging::{Helpfulness, Status};
use footnote::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

use Helpfulness::{Helpful, NotHelpful, SomewhatHelpful};

const REWARD: i128 = 1_000;

// Writing and rating run for a minute; blocks are a second apart.
const OPEN_FOR: TimeSpan = TimeSpan::from_secs(60);

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn member_name(k: u32) -> String {
    format!("member-{k}")
}

fn member(k: u32) -> ContractAddress {
    addr(&member_name(k))
}

fn subject() -> Subject {
    "https://example.com/claim".try_into().unwrap()
}

fn text(words: &str) -> Text {
    words.try_into().unwrap()
}

struct Fixture {
    env: TestEnvironmentHandle,
    code: MockContract,
    // Held for the token's lifetime; nothing reads it.
    _token_code: MockContract,
    footnote: ContractAddress,
    currency: ContractAddress,
}

impl Fixture {
    // A board started at `start()` with `members` members, taking `max_notes` notes and
    // `per_member` from each member.
    fn new(members: u32, max_notes: u32, per_member: u32) -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let organizer = addr("organizer");
        let funds = REWARD * i128::from(max_notes);

        env.advance_block_at(start() - TimeSpan::from_secs(2));
        let mut currency = organizer;
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                ERC20MetadataClient::new(&currency).initialize(&organizer, None, None, Some(0));
                ERC20Client::new(&currency).mint(&organizer, funds);
            }))
        })
        .assert_success();
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));

        // The organizer lets the board take the rewards, and deploys and starts it in one
        // transaction, so nobody can start it first.
        let terms = terms(currency, max_notes, per_member);
        let mut footnote = organizer;
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                footnote = deploy_contract(&sha256_static!("footnote"), code.as_hash());
                ERC20Client::new(&currency).adjust_allowance(&footnote, funds);
                FootnoteClient::new(&footnote).initialize(terms);
                for k in 0..members {
                    FootnoteClient::new(&footnote).add_member(member(k));
                }
            }))
        })
        .assert_success();
        env.advance_block();

        Self {
            env,
            code,
            _token_code: token_code,
            footnote,
            currency,
        }
    }

    // Run `f` against the board as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(FootnoteClient) -> R,
    ) -> TransactResult {
        let footnote = self.footnote;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(FootnoteClient::new(&footnote))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(FootnoteClient) + 'static,
    ) -> MockTransactionHandler {
        let footnote = self.footnote;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(FootnoteClient::new(&footnote))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: FootnoteError,
        f: impl FnOnce(FootnoteClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<FootnoteError>(), Some(error));
        });
    }

    // Member `k` writes a note. Returns its number.
    fn write(&self, k: u32, words: &str) -> u32 {
        let words = text(words);
        self.call(&member_name(k), move |c| c.write(subject(), words))
            .assert_return_as::<u32>()
    }

    // Member `k` gives each of `ratings`, all in one transaction.
    fn rate(&self, k: u32, ratings: Vec<(u32, Helpfulness)>) {
        self.call(&member_name(k), move |c| {
            for (note, helpfulness) in ratings {
                c.rate(note, helpfulness);
            }
        });
    }

    fn rating(&self, note: u32, k: u32) -> Option<Helpfulness> {
        let rater = member(k);
        self.call("viewer", move |c| c.rating(note, rater))
            .assert_return_as::<Option<Helpfulness>>()
    }

    fn standings(&self) -> Vec<Score> {
        self.call("viewer", |c| c.standings())
            .assert_return_as::<Scores>()
            .0
    }

    fn board(&self) -> Board {
        self.call("viewer", |c| c.board())
            .assert_return_as::<Board>()
    }

    // Wait out the board, and close it.
    fn close(&self) -> Vec<Score> {
        self.env.advance_block_at(start() + OPEN_FOR);
        let scores = self
            .call("closer", |c| c.close())
            .assert_return_as::<Scores>()
            .0;
        self.env.advance_block();
        scores
    }

    fn balance(&self, who: &ContractAddress) -> i128 {
        let (currency, who) = (self.currency, *who);
        self.call("viewer", move |_| {
            ERC20Client::new(&currency).get_balance_of(&who)
        })
        .assert_return_as::<i128>()
    }
}

// Terms for a reward in `currency` on each of `max_notes` notes, `per_member` from each member,
// open for a minute from `start()`.
fn terms(currency: ContractAddress, max_notes: u32, per_member: u32) -> Terms {
    Terms {
        currency: Address::new(currency),
        reward: REWARD,
        max_notes,
        notes_per_member: per_member,
        end: start() + OPEN_FOR,
    }
}

fn conflicts(result: TryCommitResult) -> Vec<DbConflictCode> {
    match result {
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticAll {
            conflicts,
        }) => conflicts.iter().map(|c| c.code).collect(),
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticFirst {
            first,
        }) => vec![first.code],
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/////////////////////// Two sides ///////////////////////////////////////////////////////////////////

// Members `0..SIDE` are on side A, and `SIDE..2 * SIDE` on side B.
const SIDE: u32 = 20;

fn on_side_a(k: u32) -> bool {
    k < SIDE
}

// What a note's raters think of it, by side.
#[derive(Clone, Copy)]
enum Kind {
    ForA,
    ForB,
    Good,
    Bad,
}

// What member `k` thinks of a note of `kind`. One rating in seven is "somewhat", whatever the
// note, so that the sides are not perfectly split.
fn opinion(kind: Kind, k: u32, note: u32) -> Helpfulness {
    if (k * 3 + note * 5).is_multiple_of(7) {
        return SomewhatHelpful;
    }
    match (kind, on_side_a(k)) {
        (Kind::ForA, true) | (Kind::ForB, false) | (Kind::Good, _) => Helpful,
        _ => NotHelpful,
    }
}

// Notes: three each side likes, written by that side, then one both like and one neither does.
const NOTES: u32 = 8;
// Where in `KINDS` the note both sides like is, and the note neither does.
const BOTH_LIKE: usize = 6;
const NEITHER_LIKES: usize = 7;
const KINDS: [(Kind, u32); NOTES as usize] = [
    (Kind::ForA, 0),
    (Kind::ForA, 1),
    (Kind::ForA, 2),
    (Kind::ForB, SIDE),
    (Kind::ForB, SIDE + 1),
    (Kind::ForB, SIDE + 2),
    (Kind::Good, 3),
    (Kind::Bad, SIDE + 3),
];

// A board of two sides, with `KINDS`' notes written and rated by every member but their author.
fn two_sides() -> Fixture {
    two_sides_with(KINDS)
}

fn two_sides_with(kinds: [(Kind, u32); NOTES as usize]) -> Fixture {
    let f = Fixture::new(2 * SIDE, NOTES, 1);
    for (kind, author) in kinds {
        let words = match kind {
            Kind::ForA => "Side A is right",
            Kind::ForB => "Side B is right",
            Kind::Good => "The photo is from 2019; here is the original",
            Kind::Bad => "Everyone knows this is fake",
        };
        f.write(author, words);
        f.env.advance_block();
    }
    for k in 0..2 * SIDE {
        let ratings = (0..NOTES)
            .filter(|&n| kinds[n as usize].1 != k)
            .map(|n| (n, opinion(kinds[n as usize].0, k, n)))
            .collect();
        f.rate(k, ratings);
    }
    f.env.advance_block();
    f
}

/////////////////////// A board /////////////////////////////////////////////////////////////////////

// Two sides of twenty rate eight notes. Only the note both sides like is helpful, and only its
// author is paid; the note neither side likes is not helpful; the six each side likes need more
// ratings. The organizer gets back the seven rewards not paid.
#[test]
fn a_board_pays_for_notes_both_sides_find_helpful() {
    let f = two_sides();
    let scores = f.close();
    for (n, (kind, _)) in KINDS.iter().enumerate() {
        let expected = match kind {
            Kind::Good => Status::Helpful,
            Kind::Bad => Status::NotHelpful,
            Kind::ForA | Kind::ForB => Status::NeedsMoreRatings,
        };
        assert_eq!(scores[n].status, expected, "note {n}");
    }
    assert!(scores.iter().all(|s| s.ratings == 2 * SIDE - 1));

    assert_eq!(f.board().phase, Phase::Closed);
    assert_eq!(f.balance(&member(KINDS[BOTH_LIKE].1)), REWARD);
    assert_eq!(f.balance(&addr("organizer")), 7 * REWARD);
    assert_eq!(f.balance(&f.footnote), 0);
}

// The notes each side likes have the largest factors, of opposite signs; the notes both or
// neither side like, the smallest.
#[test]
fn the_factor_tells_the_sides_apart() {
    let f = two_sides();
    let scores = f.standings();
    let first_for_a = KINDS
        .iter()
        .position(|(kind, _)| matches!(kind, Kind::ForA))
        .unwrap();
    let a = scores[first_for_a].factor.signum();
    let smallest_partisan = KINDS
        .iter()
        .zip(&scores)
        .filter(|((kind, _), _)| matches!(kind, Kind::ForA | Kind::ForB))
        .map(|(_, score)| score.factor.abs())
        .min()
        .unwrap();
    for (n, ((kind, _), score)) in KINDS.iter().zip(&scores).enumerate() {
        match kind {
            Kind::ForA => assert_eq!(score.factor.signum(), a, "note {n}"),
            Kind::ForB => assert_eq!(score.factor.signum(), -a, "note {n}"),
            Kind::Good | Kind::Bad => assert!(score.factor.abs() < smallest_partisan, "note {n}"),
        }
    }
}

// The standings can be read while the board is open, and the close's are the last of them.
#[test]
fn the_standings_are_live_until_the_close() {
    let f = Fixture::new(6, 2, 1);
    f.write(0, "A note");
    f.env.advance_block();
    let before = f.standings();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].ratings, 0);
    assert_eq!(before[0].status, Status::NeedsMoreRatings);

    for k in 1..6 {
        f.rate(k, vec![(0, Helpful)]);
    }
    f.env.advance_block();
    let during = f.standings();
    assert_eq!(during[0].ratings, 5);

    let closed = f.close();
    assert_eq!(closed, during);
    assert_eq!(f.standings(), closed);
}

// Nobody rated anything: nothing is helpful, and every reward goes back to the organizer.
#[test]
fn a_board_nobody_rated_returns_every_reward() {
    let f = Fixture::new(3, 4, 2);
    f.write(0, "A note");
    let scores = f.close();
    assert_eq!(scores[0].status, Status::NeedsMoreRatings);
    assert_eq!(f.balance(&addr("organizer")), 4 * REWARD);
    assert_eq!(f.balance(&member(0)), 0);
}

/////////////////////// Incentives ////////////////////////////////////////////////////////////////

// The larger side writes a note, and every one of its members rates it helpful; the other side
// does not rate it at all. Thirty to ten, it is still not helpful, and earns nothing: all its
// support comes from one side, which its factor explains.
#[test]
fn a_brigade_earns_nothing() {
    let (a, b) = (30, 10);
    let f = Fixture::new(a + b, 9, 1);
    // Background: each side likes its own four notes, written by its own members.
    for n in 0..8 {
        f.write(if n < 4 { n } else { a + n }, "Background");
        f.env.advance_block();
    }
    let brigaded = f.write(4, "Side A's talking point");
    f.env.advance_block();
    for k in 0..a + b {
        let mut ratings: Vec<(u32, Helpfulness)> = (0..8u32)
            .filter(|&n| n != k && n + a != k)
            .map(|n| {
                let likes = (n < 4) == (k < a);
                (n, if likes { Helpful } else { NotHelpful })
            })
            .collect();
        if k < a && k != 4 {
            ratings.push((brigaded, Helpful));
        }
        f.rate(k, ratings);
    }
    f.env.advance_block();

    let scores = f.close();
    assert_eq!(scores[brigaded as usize].ratings, a - 1);
    assert_eq!(scores[brigaded as usize].status, Status::NeedsMoreRatings);
    assert_eq!(f.balance(&member(4)), 0);
    assert_eq!(f.balance(&addr("organizer")), 9 * REWARD);
}

// A note's reward does not depend on any other note's status, so no author gains by sinking
// another's: two helpful notes are each paid in full.
#[test]
fn every_helpful_note_is_paid_in_full() {
    let mut kinds = KINDS;
    kinds[NEITHER_LIKES].0 = Kind::Good;
    let f = two_sides_with(kinds);
    let scores = f.close();
    assert_eq!(scores[BOTH_LIKE].status, Status::Helpful);
    assert_eq!(scores[NEITHER_LIKES].status, Status::Helpful);
    assert_eq!(f.balance(&member(kinds[BOTH_LIKE].1)), REWARD);
    assert_eq!(f.balance(&member(kinds[NEITHER_LIKES].1)), REWARD);
    assert_eq!(f.balance(&addr("organizer")), 6 * REWARD);
}

// Members do not rate their own notes.
#[test]
fn members_do_not_rate_their_own_notes() {
    let f = Fixture::new(2, 2, 1);
    f.write(0, "Mine");
    f.env.advance_block();
    f.refused(&member_name(0), FootnoteError::OwnNote, |c| {
        c.try_rate(0, Helpful).unwrap_err()
    });
    f.rate(1, vec![(0, Helpful)]);
}

/////////////////////// Concurrency /////////////////////////////////////////////////////////////////

// Every member's rating lands in the same block: each member's ratings are in a cell of their
// own, so no two members' ratings touch the same cell.
#[test]
fn every_member_rates_in_one_block() {
    let members = 64;
    let f = Fixture::new(members + 1, 1, 1);
    f.write(members, "A note");
    f.env.advance_block();
    let mut txs: Vec<_> = (0..members)
        .map(|k| f.pending(&member_name(k), |c| c.rate(0, Helpful)))
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();
    assert_eq!(f.standings()[0].ratings, members);
}

// A member's two ratings in one block would each write their cell from the same start. Different
// rows conflict, so one lands, and the member rates again in a later block.
#[test]
fn a_member_rates_once_a_block() {
    let f = Fixture::new(3, 2, 1);
    f.write(0, "One");
    f.env.advance_block();
    f.write(1, "Two");
    f.env.advance_block();
    let mut first = f.pending(&member_name(2), |c| c.rate(0, Helpful));
    let mut second = f.pending(&member_name(2), |c| c.rate(1, NotHelpful));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ValueMismatch));
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.rating(0, 2), Some(Helpful));
    assert_eq!(f.rating(1, 2), None);

    // In a later block, the second lands too.
    f.rate(2, vec![(1, NotHelpful)]);
    f.env.advance_block();
    assert_eq!(f.rating(0, 2), Some(Helpful));
    assert_eq!(f.rating(1, 2), Some(NotHelpful));
}

// The same rating twice in one block, a retry say, writes the same row twice. Equal writes do
// not conflict, so both land, and the row is what one would have written: rating twice is rating
// once, and needs no lock.
#[test]
fn rating_twice_is_rating_once() {
    let f = Fixture::new(2, 1, 1);
    f.write(0, "One");
    f.env.advance_block();
    let mut first = f.pending(&member_name(1), |c| c.rate(0, Helpful));
    let mut retry = f.pending(&member_name(1), |c| c.rate(0, Helpful));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(retry.try_commit_transaction(), TryCommitResult::Ok);
    drop((first, retry));
    f.env.advance_block();
    assert_eq!(f.rating(0, 1), Some(Helpful));
    assert_eq!(f.standings()[0].ratings, 1);
}

// Two members added in one block would both take the next number. Equal writes of the board do
// not conflict; the exclusive lock does, so one lands, and every member has a row of their own.
#[test]
fn members_are_numbered_one_a_block() {
    let f = Fixture::new(0, 1, 1);
    let mut one = f.pending("organizer", |c| {
        c.add_member(member(0));
    });
    let mut two = f.pending("organizer", |c| {
        c.add_member(member(1));
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.board().members, 1);
    let second = member(1);
    let membership = f
        .call("viewer", move |c| c.membership(second))
        .assert_return_as::<Option<Member>>();
    assert_eq!(membership, None);
}

// Two notes in one block would take the same number. The exclusive lock on the board lets one
// land, and the other author writes theirs in a later block.
#[test]
fn notes_are_numbered_one_a_block() {
    let f = Fixture::new(2, 2, 1);
    let mut one = f.pending(&member_name(0), |c| {
        c.write(subject(), text("One"));
    });
    let mut two = f.pending(&member_name(1), |c| {
        c.write(subject(), text("Two"));
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();
    assert_eq!(f.board().notes, 1);
    assert_eq!(f.write(1, "Two"), 1);
}

// Two closes in one block would both find the board open, and pay every reward. The exclusive
// lock lets one land, so each is paid once.
#[test]
fn two_closes_in_one_block_pay_once() {
    let f = two_sides();
    f.env.advance_block_at(start() + OPEN_FOR);
    let mut one = f.pending("closer", |c| {
        c.close();
    });
    let mut two = f.pending("other", |c| {
        c.close();
    });
    assert_eq!(one.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(two.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((one, two));
    f.env.advance_block();

    assert_eq!(f.balance(&member(KINDS[BOTH_LIKE].1)), REWARD);
    assert_eq!(f.balance(&addr("organizer")), 7 * REWARD);
    assert_eq!(f.balance(&f.footnote), 0);
    f.refused("other", FootnoteError::BoardClosed, |c| {
        c.try_close().unwrap_err()
    });
}

// The same ratings, given in another order across blocks, close with the same scores, to the
// last bit: the fit is a function of the ratings, and sums of them are exact.
#[test]
fn the_order_of_the_ratings_does_not_matter() {
    let orders: [&dyn Fn(u32) -> u32; 3] =
        [&|k| k, &|k| 2 * SIDE - 1 - k, &|k| (k * 7) % (2 * SIDE)];
    let mut closes = Vec::new();
    for order in orders {
        let f = Fixture::new(2 * SIDE, NOTES, 1);
        for (kind, author) in KINDS {
            let words = if matches!(kind, Kind::Good) {
                "Good"
            } else {
                "Other"
            };
            f.write(author, words);
            f.env.advance_block();
        }
        // One member a block, in this order, and each member's notes from the last back.
        for i in 0..2 * SIDE {
            let k = order(i);
            let ratings = (0..NOTES)
                .rev()
                .filter(|&n| KINDS[n as usize].1 != k)
                .map(|n| (n, opinion(KINDS[n as usize].0, k, n)))
                .collect();
            f.rate(k, ratings);
            f.env.advance_block();
        }
        closes.push(f.close());
    }
    assert_eq!(closes[0], closes[1]);
    assert_eq!(closes[0], closes[2]);
}

// A member may change their mind until the end: the close counts the last rating. Every rater
// of the note neither side liked changes their mind, and it is helpful.
#[test]
fn a_rating_can_change_until_the_end() {
    let f = two_sides();
    assert_eq!(f.standings()[NEITHER_LIKES].status, Status::NotHelpful);
    let (note, author) = (NEITHER_LIKES as u32, KINDS[NEITHER_LIKES].1);
    for k in (0..2 * SIDE).filter(|&k| k != author) {
        f.rate(k, vec![(note, opinion(Kind::Good, k, note))]);
    }
    f.env.advance_block();
    assert_eq!(f.rating(note, 1), Some(Helpful));
    let scores = f.close();
    assert_eq!(scores[NEITHER_LIKES].ratings, 2 * SIDE - 1);
    assert_eq!(scores[NEITHER_LIKES].status, Status::Helpful);
}

/////////////////////// Rules ///////////////////////////////////////////////////////////////////////

// Only members write and rate.
#[test]
fn only_members_write_and_rate() {
    let f = Fixture::new(1, 1, 1);
    f.write(0, "A note");
    f.env.advance_block();
    f.refused("stranger", FootnoteError::NotAMember, |c| {
        c.try_write(subject(), text("Mine")).unwrap_err()
    });
    f.refused("stranger", FootnoteError::NotAMember, |c| {
        c.try_rate(0, Helpful).unwrap_err()
    });
}

// A member writes only their share of notes, and the board takes only so many. Empty notes and
// notes that are not there are refused.
#[test]
fn notes_are_limited() {
    let f = Fixture::new(3, 3, 2);
    f.write(0, "One");
    f.env.advance_block();
    f.write(0, "Two");
    f.env.advance_block();
    f.refused(&member_name(0), FootnoteError::NoNotesLeft, |c| {
        c.try_write(subject(), text("Three")).unwrap_err()
    });
    f.refused(&member_name(1), FootnoteError::EmptyNote, |c| {
        c.try_write(subject(), text("   ")).unwrap_err()
    });
    f.write(1, "Three");
    f.env.advance_block();
    f.refused(&member_name(2), FootnoteError::BoardFull, |c| {
        c.try_write(subject(), text("Four")).unwrap_err()
    });
    f.refused(&member_name(2), FootnoteError::NoSuchNote, |c| {
        c.try_rate(3, Helpful).unwrap_err()
    });
    let note = f.call("viewer", |c| c.note(1)).assert_return_as::<Note>();
    assert_eq!(note.author, member(0));
    assert_eq!(note.text, text("Two"));
}

// Writing and rating end at the end; the close comes after it, once.
#[test]
fn the_board_ends_at_the_end() {
    let f = Fixture::new(2, 2, 1);
    f.write(0, "A note");
    f.refused("closer", FootnoteError::NotEnded, |c| {
        c.try_close().unwrap_err()
    });
    f.env.advance_block_at(start() + OPEN_FOR);
    f.refused(&member_name(1), FootnoteError::Ended, |c| {
        c.try_rate(0, Helpful).unwrap_err()
    });
    f.refused(&member_name(1), FootnoteError::Ended, |c| {
        c.try_write(subject(), text("Late")).unwrap_err()
    });
    f.refused("organizer", FootnoteError::Ended, |c| {
        c.try_add_member(member(9)).unwrap_err()
    });
    f.call("closer", |c| c.close());
    f.env.advance_block();
    f.refused(&member_name(1), FootnoteError::BoardClosed, |c| {
        c.try_rate(0, Helpful).unwrap_err()
    });
}

// Only the organizer adds members, each once, and at most `MAX_MEMBERS`.
#[test]
fn the_roster_is_the_organizers() {
    let f = Fixture::new(0, 1, 1);
    f.refused("stranger", FootnoteError::NotOrganizer, |c| {
        c.try_add_member(addr("stranger")).unwrap_err()
    });
    f.call("organizer", |c| {
        assert_eq!(c.add_member(member(0)), 0);
        assert_eq!(
            c.try_add_member(member(0)).unwrap_err().try_as(),
            Some(FootnoteError::AlreadyAMember)
        );
        for k in 1..MAX_MEMBERS {
            assert_eq!(c.add_member(member(k)), k);
        }
        assert_eq!(
            c.try_add_member(addr("one-more")).unwrap_err().try_as(),
            Some(FootnoteError::TooManyMembers)
        );
    });
    f.env.advance_block();
    assert_eq!(f.board().members, MAX_MEMBERS);
    let last = member(MAX_MEMBERS - 1);
    let membership = f
        .call("viewer", move |c| c.membership(last))
        .assert_return_as::<Option<Member>>();
    assert_eq!(
        membership,
        Some(Member {
            number: MAX_MEMBERS - 1,
            notes: 0
        })
    );
}

// Terms a board cannot run on are refused, and a board starts once.
#[test]
fn terms_must_make_sense() {
    let f = Fixture::new(0, 1, 1);
    let currency = f.currency;
    let good = terms(currency, 4, 2);
    let bad = [
        Terms {
            currency: Address::new(ContractAddress::default()),
            ..good
        },
        Terms { reward: 0, ..good },
        Terms {
            max_notes: 0,
            ..good
        },
        Terms {
            max_notes: 65,
            ..good
        },
        Terms {
            notes_per_member: 0,
            ..good
        },
        Terms {
            notes_per_member: 5,
            ..good
        },
        Terms {
            reward: i128::MAX,
            ..good
        },
        Terms {
            end: start() - TimeSpan::from_secs(1),
            ..good
        },
    ];
    let code = f.code.as_hash();
    for (k, terms) in bad.into_iter().enumerate() {
        f.env
            .transact(|tx| {
                tx.call(&addr(&format!("organizer-{k}")))
                    .run(AssertUnwindSafe(|| {
                        let board = deploy_contract(&sha256_static!("footnote"), code);
                        let refused = FootnoteClient::new(&board)
                            .try_initialize(terms)
                            .unwrap_err();
                        assert_eq!(
                            refused.try_as::<FootnoteError>(),
                            Some(FootnoteError::InvalidTerms),
                            "terms {k}"
                        );
                    }))
            })
            .assert_success();
    }
    f.refused("organizer", FootnoteError::AlreadyInitialized, |c| {
        c.try_initialize(good).unwrap_err()
    });
}
