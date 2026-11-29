use erc20::{ERC20Client, ERC20MetadataClient};
use golf::bf::MAX_PROGRAM;
use golf::*;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const PRIZE: i128 = 1_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// Blocks are a second apart from the start, so each block is a tick of its own. Play runs for a
// minute, and reveals for another.
fn play_end() -> TimePoint {
    start() + TimeSpan::from_secs(60)
}
fn reveal_end() -> TimePoint {
    start() + TimeSpan::from_secs(120)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(golfer: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(golfer.as_bytes()).into())
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every reveal in these tests checks it against the contract's own.
fn commitment_of(hole: &ContractAddress, golfer: &str, program: &[u8]) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(hole.as_ref());
    hasher.update(addr(golfer).as_ref());
    hasher.update(*salt(golfer));
    hasher.update(program);
    SHA256Hash::new(hasher.finalize().into())
}

fn program(bytes: &[u8]) -> Program {
    Program::from_slice(bytes).unwrap()
}

/////////////////////// Entries ///////////////////////////////////////////////////////////////

const HELLO: &[u8] = b"Hello, World!";

// The shortest known program that prints "Hello, World!", in 72 bytes.
const HELLO_72: &[u8] = b"+[-->-[>>+>-----<<]<--<---]>-.>>>+.>>..+++[.>]<<<<.+++.------.<<-.>>>>+.";

// Set each byte from the last by `+` or `-`, and print it: long, but always right.
fn naive(target: &[u8]) -> Vec<u8> {
    let mut program = Vec::new();
    let mut cell = 0u8;
    for &byte in target {
        let up = byte.wrapping_sub(cell);
        if up <= 128 {
            program.extend(std::iter::repeat_n(b'+', up as usize));
        } else {
            program.extend(std::iter::repeat_n(b'-', 256 - up as usize));
        }
        program.push(b'.');
        cell = byte;
    }
    program
}

// The naive program, with the first byte built by a loop instead: eight times an eighth of it,
// counted down in the next cell. A first improvement.
fn looped(target: &[u8]) -> Vec<u8> {
    let first = target[0];
    let mut program = b">++++++++[<".to_vec();
    program.extend(std::iter::repeat_n(b'+', (first / 8) as usize));
    program.extend(b">-]<");
    program.extend(std::iter::repeat_n(b'+', (first % 8) as usize));
    program.push(b'.');
    let rest = naive(
        &target[1..]
            .iter()
            .map(|b| b.wrapping_sub(first))
            .collect::<Vec<_>>(),
    );
    program.extend(rest);
    program
}

// `entry`, made `pairs * 2` bytes longer with moves that cancel: the same run, a longer entry.
fn padded(entry: &[u8], pairs: usize) -> Vec<u8> {
    [b"<>".repeat(pairs), entry.to_vec()].concat()
}

/////////////////////// The fixture ///////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every golfer paying the green fee their storage needs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    golf: ContractAddress,
    prize: Address<ERC20Client>,
    terms: Terms,
}

impl Fixture {
    fn new(target: &[u8], golfers: &[String]) -> Self {
        Self::with_storage(target, golfers, Storage::Free)
    }

    // A hole asking for `target`, opened by the sponsor at `start()`, with a prize of `PRIZE`.
    // Returns in a block a second later, in play.
    fn with_storage(target: &[u8], golfers: &[String], storage: Storage) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let sponsor = addr("sponsor");
        let golfers: Vec<_> = golfers.iter().map(|g| addr(g)).collect();
        let item = commitment_cost(&env);
        let green_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in golfers.iter().chain([&sponsor, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                green_fee_needed(item)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let mut terms = Terms {
            target: Target::from_slice(target).unwrap(),
            max_steps: 100_000,
            play_end: play_end(),
            reveal_end: reveal_end(),
            prize: Prize {
                token: Address::new(ContractAddress::default()),
                amount: PRIZE,
            },
            green_fee,
        };

        // Set up the prize token a block before the hole opens.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut token = sponsor;
        env.transact(|tx| {
            tx.call(&sponsor).run(AssertUnwindSafe(|| {
                token = deploy_contract(&sha256_static!("prize"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&token, NATIVE / 10);
                }
                ERC20MetadataClient::new(&token).initialize(&sponsor, None, None, Some(0));
                ERC20Client::new(&token).mint(&sponsor, PRIZE);
            }))
        })
        .assert_success();
        terms.prize.token = Address::new(token);

        // Deploy and open the hole in one transaction, so nobody can open it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut golf = sponsor;
        let opening = terms.clone();
        env.transact(|tx| {
            tx.call(&sponsor).run(AssertUnwindSafe(|| {
                golf = deploy_contract(&sha256_static!("golf"), code.as_hash());
                if storage == Storage::Priced {
                    // For the hole's own two items, the hole and its outcome, with room to spare.
                    native.transfer(&golf, NATIVE / 100);
                }
                ERC20Client::new(&token).adjust_allowance(&golf, PRIZE);
                GolfClient::new(&golf).initialize(opening);
            }))
        })
        .assert_success();
        env.advance_block();

        if green_fee > 0 {
            for golfer in &golfers {
                env.transact(|tx| {
                    tx.call(golfer).run(move || {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&golf, NATIVE / 2)
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _codes: [code, token_code],
            golf,
            prize: Address::new(token),
            terms,
        }
    }

    // Run `f` against the hole as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(GolfClient) -> R) -> TransactResult {
        let golf = self.golf;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(GolfClient::new(&golf))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(GolfClient) + 'static,
    ) -> MockTransactionHandler {
        let golf = self.golf;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(GolfClient::new(&golf))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: GolfError, f: impl FnOnce(GolfClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<GolfError>(), Some(error));
        });
    }

    fn commit(&self, golfer: &str, entry: &[u8]) {
        let hash = commitment_of(&self.golf, golfer, entry);
        self.call(golfer, move |c| c.commit(hash));
    }

    fn reveal(&self, golfer: &str, entry: &[u8]) -> Card {
        let (entry, salt) = (program(entry), salt(golfer));
        self.call(golfer, move |c| c.reveal(entry, salt))
            .assert_return_as::<Card>()
    }

    fn refused_reveal(&self, golfer: &str, entry: &[u8], error: GolfError) {
        let (entry, salt) = (program(entry), salt(golfer));
        self.refused(golfer, error, move |c| {
            c.try_reveal(entry, salt).unwrap_err()
        });
    }

    fn settle(&self) -> Option<Leader> {
        self.env.advance_block_at(reveal_end());
        let winner = self
            .call("anyone", |c| c.settle())
            .assert_return_as::<Option<Leader>>();
        self.env.advance_block();
        winner
    }

    fn claim(&self, golfer: &str) -> i128 {
        let golfer = addr(golfer);
        self.call("anyone", move |c| c.claim(&golfer))
            .assert_return_as::<i128>()
    }

    fn leader(&self) -> Option<Leader> {
        self.call("viewer", |c| c.leader_now())
            .assert_return_as::<Option<Leader>>()
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    fn prize_of(&self, holder: &str) -> i128 {
        self.balance(self.prize.address(), &addr(holder))
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }
}

// The network's price of the largest item a golfer stores, a commitment: a hash and a tick.
fn commitment_cost(env: &TestEnvironmentHandle) -> i128 {
    env.get_current_cost_model().bytestring_cost(32 + 4)
}

// The codes of the conflicts that kept a transaction out of its block.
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

fn winner(length: usize, tick: u32, golfers: u32) -> Option<Leader> {
    Some(Leader {
        length: length as u32,
        tick,
        golfers,
    })
}

/////////////////////// Playing a hole ////////////////////////////////////////////////////////

// Three golfers play "Hello, World!": Alice with the naive program, Bob with a loop for the first
// letter, and Carol with the shortest known one, committed last. The shortest wins, whenever it
// was committed.
#[test]
fn the_shortest_entry_wins() {
    let golfers = ["alice", "bob", "carol"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    let (alice, bob) = (naive(HELLO), looped(HELLO));
    assert_eq!((alice.len(), bob.len(), HELLO_72.len()), (366, 318, 72));

    f.commit("alice", &alice);
    f.env.advance_block();
    f.commit("bob", &bob);
    f.env.advance_block();
    f.commit("carol", HELLO_72);

    f.env.advance_block_at(play_end());
    assert_eq!(f.reveal("alice", &alice).length, 366);
    assert_eq!(f.reveal("bob", &bob).length, 318);
    let carol = f.reveal("carol", HELLO_72);
    assert_eq!((carol.length, carol.tick), (72, 3));
    f.env.advance_block();

    assert_eq!(f.settle(), winner(72, 3, 1));
    assert_eq!(f.claim("carol"), PRIZE);
    f.refused("alice", GolfError::NotAWinner, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });
    f.env.advance_block();
    assert_eq!(f.prize_of("carol"), PRIZE);
    assert_eq!(f.prize_of("sponsor"), 0);
}

// Of two entries of one length, the one committed earlier wins: a golfer who found it first is
// not beaten by one who found it later, or copied it. A golfer who commits again dates from the
// new commitment, even to the same entry.
#[test]
fn a_tie_in_length_goes_to_the_earlier_commitment() {
    let golfers = ["alice", "bob", "carol"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("carol", HELLO_72);
    f.env.advance_block();
    f.commit("alice", HELLO_72);
    f.env.advance_block();
    f.commit("bob", HELLO_72);
    f.env.advance_block();
    // Carol commits again: the same entry, three ticks later.
    f.commit("carol", HELLO_72);

    f.env.advance_block_at(play_end());
    for golfer in golfers {
        f.reveal(&golfer, HELLO_72);
    }
    f.env.advance_block();
    assert_eq!(f.settle(), winner(72, 2, 1));
    assert_eq!(f.claim("alice"), PRIZE);
}

// Golfers who commit entries of one length in one tick tie, and share the prize. What does not
// divide evenly goes back to the sponsor.
#[test]
fn golfers_tied_in_length_and_tick_share_the_prize() {
    let golfers = ["alice", "bob", "carol"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    for golfer in &golfers {
        f.commit(golfer, HELLO_72);
    }
    f.env.advance_block_at(play_end());
    for golfer in &golfers {
        f.reveal(golfer, HELLO_72);
    }
    f.env.advance_block();

    assert_eq!(f.settle(), winner(72, 1, 3));
    assert_eq!(f.prize_of("sponsor"), 1);
    for golfer in &golfers {
        assert_eq!(f.claim(golfer), 333);
    }
}

// The leaderboard shows the best entry revealed so far, as of each block's start.
#[test]
fn the_leader_shows_during_reveals() {
    let golfers = ["alice", "bob"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("alice", &naive(HELLO));
    f.commit("bob", HELLO_72);
    f.env.advance_block_at(play_end());
    assert_eq!(f.leader(), None);

    f.reveal("alice", &naive(HELLO));
    f.env.advance_block();
    let leader = |length, golfers| Leader {
        length,
        tick: 1,
        golfers,
    };
    assert_eq!(f.leader(), Some(leader(366, 1)));
    f.reveal("bob", HELLO_72);
    f.env.advance_block();
    assert_eq!(f.leader(), Some(leader(72, 1)));
}

/////////////////////// A crowd in one block //////////////////////////////////////////////////

const CROWD: usize = 100;

// Golfer `i` enters the shortest program padded by `i % 7` pairs: one in seven of the crowd ties
// for the win.
fn crowd_entry(i: usize) -> Vec<u8> {
    padded(HELLO_72, i % 7)
}

// Run one transaction for each golfer in the crowd in a single block, each executed before any
// commits, and commit them in the order `order` gives. Each must commit.
fn crowd_in_one_block(
    f: &Fixture,
    order: impl Iterator<Item = usize>,
    step: impl Fn(usize, GolfClient) + Clone + 'static,
) {
    let mut pending: Vec<_> = (0..CROWD)
        .map(|i| {
            let step = step.clone();
            Some(f.pending(&format!("golfer-{i}"), move |c| step(i, c)))
        })
        .collect();
    for i in order {
        let mut tx = pending[i].take().unwrap();
        assert_eq!(
            tx.try_commit_transaction(),
            TryCommitResult::Ok,
            "golfer {i} conflicted"
        );
    }
    drop(pending);
    f.env.advance_block();
}

// A crowd commits in one block, and reveals in one block, under the network's storage prices.
// Nobody's transaction conflicts with anybody's: each first commitment pays its green fee into the
// hole's native balance, and the deposits for the crowd's storage come out of it, all in one
// block, and every reveal adds to counts that merge, even those of the scores that improve on
// each other. The order a block takes them in makes no difference to the outcome.
#[test]
fn a_crowd_commits_and_reveals_in_one_block_without_conflict_in_any_order() {
    let hole = |forward: bool| {
        let f = Fixture::with_storage(HELLO, &names("golfer", CROWD), Storage::Priced);
        let opened = f.native(&f.golf);
        let order = |n: usize| -> Box<dyn Iterator<Item = usize>> {
            if forward {
                Box::new(0..n)
            } else {
                Box::new((0..n).rev())
            }
        };
        let golf = f.golf;
        crowd_in_one_block(&f, order(CROWD), move |i, c| {
            c.commit(commitment_of(
                &golf,
                &format!("golfer-{i}"),
                &crowd_entry(i),
            ))
        });
        f.env.advance_block_at(play_end());
        crowd_in_one_block(&f, order(CROWD), |i, c| {
            let card = c.reveal(program(&crowd_entry(i)), salt(&format!("golfer-{i}")));
            assert_eq!(card.length as usize, 72 + 2 * (i % 7));
        });

        // Every golfer paid the fee once, and the fees covered the crowd's storage.
        let fee = f.terms.green_fee;
        for i in 0..CROWD {
            assert_eq!(f.native(&addr(&format!("golfer-{i}"))), NATIVE - fee);
        }
        assert!(f.native(&f.golf) >= opened);
        let outcome = f.settle();
        (f, outcome)
    };

    let (forward, outcome) = hole(true);
    let (_, backward) = hole(false);
    assert_eq!(outcome, backward);
    // Golfers 0, 7, 14, ..., 98: fifteen of them. The fixture spent a block on allowances, so the
    // crowd committed in tick 2.
    assert_eq!(outcome, winner(72, 2, 15));
    assert_eq!(forward.claim("golfer-98"), PRIZE / 15);
}

// The race a single best-score value would lose. In the last block of reveals, Bob reveals the
// better entry, and Mallory, who has a worse one that still beats the leader, reveals in the same
// block to knock Bob's out. Had the leader been one value, the two would have written it
// differently, and the block would have left one of them out, whichever it chose. Here both land,
// and Bob wins.
#[test]
fn a_rival_in_the_last_block_cannot_knock_out_a_better_entry() {
    let golfers = ["alice", "bob", "mallory"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    let (alice, mallory) = (naive(HELLO), looped(HELLO));
    f.commit("mallory", &mallory);
    f.env.advance_block();
    f.commit("alice", &alice);
    f.commit("bob", HELLO_72);
    f.env.advance_block_at(play_end());
    f.reveal("alice", &alice);

    f.env
        .advance_block_at(reveal_end() - TimeSpan::from_secs(1));
    let mut bob = f.pending("bob", |c| {
        c.reveal(program(HELLO_72), salt("bob"));
    });
    let mut rival = f.pending("mallory", move |c| {
        c.reveal(program(&mallory), salt("mallory"));
    });
    assert_eq!(rival.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    drop((bob, rival));

    assert_eq!(f.settle(), winner(72, 2, 1));
}

/////////////////////// What a reveal must be //////////////////////////////////////////////////

// A reveal must be the program and salt its golfer committed to. A copy of someone else's
// commitment is no use either: the commitment names its golfer.
#[test]
fn a_reveal_must_be_what_was_committed() {
    let golfers = ["alice", "eve"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("alice", HELLO_72);
    // Eve commits to Alice's commitment, as she might copy it from Alice's transaction.
    let copied = commitment_of(&f.golf, "alice", HELLO_72);
    f.call("eve", move |c| c.commit(copied));
    f.env.advance_block_at(play_end());

    f.refused_reveal(
        "alice",
        &padded(HELLO_72, 1),
        GolfError::NotWhatWasCommitted,
    );
    f.refused("alice", GolfError::NotWhatWasCommitted, |c| {
        c.try_reveal(program(HELLO_72), salt("eve")).unwrap_err()
    });
    // Eve has Alice's program and salt by now, from Alice's reveal, but her commitment is not to
    // them under her own name.
    f.refused("eve", GolfError::NotWhatWasCommitted, |c| {
        c.try_reveal(program(HELLO_72), salt("alice")).unwrap_err()
    });
    f.refused_reveal("bob", HELLO_72, GolfError::NotCommitted);

    f.reveal("alice", HELLO_72);
}

// The contract runs every entry, and refuses one that does not print the target within the
// hole's step budget, saying why. Nothing is posted for it.
#[test]
fn an_entry_that_misses_is_refused_with_the_reason() {
    let misses: [(&[u8], GolfError); 6] = [
        (b"+.", GolfError::WrongOutput),
        (&naive(b"Hello"), GolfError::TooShort),
        (b"+[]", GolfError::OutOfSteps),
        (b"+[<+]", GolfError::FellOffTape),
        (b"[", GolfError::UnmatchedBracket),
        (b"Hello, World!", GolfError::BadInstruction),
    ];
    let golfers: Vec<_> = (0..misses.len()).map(|i| format!("golfer-{i}")).collect();
    let f = Fixture::new(HELLO, &golfers);
    for (golfer, (entry, _)) in golfers.iter().zip(&misses) {
        f.commit(golfer, entry);
    }
    f.env.advance_block_at(play_end());
    for (golfer, (entry, error)) in golfers.iter().zip(misses) {
        f.refused_reveal(golfer, entry, error);
    }
    f.env.advance_block();
    assert_eq!(f.leader(), None);
}

// The step budget is the hole's: an entry that needs more steps than it allows misses, however
// short.
#[test]
fn the_step_budget_is_part_of_the_hole() {
    let golfers = ["alice"].map(String::from);
    let mut f = Fixture::new(HELLO, &golfers);
    let needs = bf::run(HELLO_72, HELLO, MAX_STEPS).unwrap();
    assert!(needs < f.terms.max_steps);
    // A second hole, on the same terms but one step too few for the shortest entry.
    let terms = Terms {
        max_steps: needs - 1,
        ..f.terms.clone()
    };
    let golf = f.golf;
    let code = register_mock_contract(&f.env);
    let token = f.prize;
    f.env
        .transact(|tx| {
            tx.call(&addr("sponsor")).run(AssertUnwindSafe(|| {
                ERC20Client::new(token.address()).mint(&addr("sponsor"), PRIZE);
                f.golf = deploy_contract(&sha256_static!("tight"), code.as_hash());
                ERC20Client::new(token.address()).adjust_allowance(&f.golf, PRIZE);
                GolfClient::new(&f.golf).initialize(terms);
            }))
        })
        .assert_success();
    f.env.advance_block();
    assert_ne!(f.golf, golf);

    f.commit("alice", HELLO_72);
    f.env.advance_block_at(play_end());
    f.refused_reveal("alice", HELLO_72, GolfError::OutOfSteps);
}

/////////////////////// Once, and in its window ///////////////////////////////////////////////

// Each step has its window: commitments until play closes, then reveals until they close, then
// settling and claims.
#[test]
fn each_step_has_its_window() {
    let golfers = ["alice", "bob"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("alice", HELLO_72);
    f.commit("bob", &naive(HELLO));
    f.refused_reveal("alice", HELLO_72, GolfError::StillInPlay);
    f.refused("alice", GolfError::RevealsOpen, |c| {
        c.try_settle().unwrap_err()
    });
    f.refused("alice", GolfError::RevealsOpen, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });

    f.env.advance_block_at(play_end());
    let late = commitment_of(&f.golf, "bob", HELLO_72);
    f.refused("bob", GolfError::PlayClosed, move |c| {
        c.try_commit(late).unwrap_err()
    });
    f.reveal("alice", HELLO_72);
    f.refused("alice", GolfError::RevealsOpen, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });

    // Once reveals close, the leaderboard is the outcome: the winner can claim before the hole
    // settles, as well as after.
    f.env.advance_block_at(reveal_end());
    f.refused_reveal("bob", &naive(HELLO), GolfError::RevealsClosed);
    assert_eq!(f.claim("alice"), PRIZE);
}

// A card is set exclusively, so two reveals from one golfer in one block cannot both commit: the
// score is posted once. After that, a reveal is refused.
#[test]
fn a_golfer_reveals_once() {
    let golfers = ["alice"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("alice", HELLO_72);
    f.env.advance_block_at(play_end());
    let reveal = |c: GolfClient| {
        c.reveal(program(HELLO_72), salt("alice"));
    };
    let mut a = f.pending("alice", reveal);
    let mut b = f.pending("alice", reveal);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(
        conflicts(b.try_commit_transaction()),
        vec![DbConflictCode::ExclusiveLockDenied]
    );
    drop((a, b));
    f.env.advance_block();

    f.refused_reveal("alice", HELLO_72, GolfError::AlreadyRevealed);
    assert_eq!(f.leader().map(|l| l.golfers), Some(1));
}

// Two claims for one winner in one block both find the winner's commitment, but only one can
// delete it: the other cannot commit. The winner is paid once, and later claims are refused.
#[test]
fn a_claim_pays_once() {
    let golfers = ["alice", "bob"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("alice", HELLO_72);
    f.commit("bob", HELLO_72);
    f.env.advance_block_at(play_end());
    f.reveal("alice", HELLO_72);
    f.reveal("bob", HELLO_72);
    f.settle();

    let alice = addr("alice");
    let claim = move |c: GolfClient| {
        c.claim(&alice);
    };
    let mut a = f.pending("alice", claim);
    let mut b = f.pending("bob", claim);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(
        conflicts(b.try_commit_transaction()),
        vec![DbConflictCode::ExclusiveLockDenied]
    );
    drop((a, b));
    f.env.advance_block();

    assert_eq!(f.prize_of("alice"), PRIZE / 2);
    f.refused("bob", GolfError::AlreadyClaimed, |c| {
        c.try_claim(&alice).unwrap_err()
    });
    assert_eq!(f.claim("bob"), PRIZE / 2);
    // The card stays, as the record of the win.
    let card = f
        .call("viewer", move |c| c.card_of(&alice))
        .assert_return_as::<Option<Card>>();
    assert_eq!(card.map(|c| c.length), Some(72));
}

// The hole settles once. Two settlements in one block cannot both commit, and a later one is
// refused.
#[test]
fn the_hole_settles_once() {
    let golfers = ["alice"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.env.advance_block_at(reveal_end());
    let settle = |c: GolfClient| {
        c.settle();
    };
    let mut a = f.pending("alice", settle);
    let mut b = f.pending("bob", settle);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    // The second also conflicts over the prize it would pay out a second time.
    assert!(conflicts(b.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((a, b));
    f.env.advance_block();
    f.refused("bob", GolfError::AlreadySettled, |c| {
        c.try_settle().unwrap_err()
    });
    assert_eq!(f.prize_of("sponsor"), PRIZE);
}

// Nothing can stay stuck. A hole nobody solves gives the prize back to its sponsor, and has no
// winner to pay.
#[test]
fn a_hole_nobody_solves_returns_the_prize() {
    let golfers = ["alice"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    f.commit("alice", b"+.");
    f.env.advance_block_at(play_end());
    f.refused_reveal("alice", b"+.", GolfError::WrongOutput);

    assert_eq!(f.settle(), None);
    assert_eq!(f.prize_of("sponsor"), PRIZE);
    f.refused("alice", GolfError::NotAWinner, |c| {
        c.try_claim(&addr("alice")).unwrap_err()
    });
    assert!(f.call("viewer", |c| c.settled()).assert_return_as::<bool>());
}

// A hole opens once, on terms anyone could play.
#[test]
fn terms_are_checked_once() {
    let f = Fixture::new(HELLO, &[]);
    let terms = f.terms.clone();
    f.refused("sponsor", GolfError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });
    assert!(!f.call("viewer", |c| c.settled()).assert_return_as::<bool>());

    let good = f.terms.clone();
    let now = start() + TimeSpan::from_secs(1);
    let bad = [
        Terms {
            play_end: now,
            ..good.clone()
        },
        Terms {
            play_end: now + TimeSpan::from_secs(MAX_TICKS) + TimeSpan::from_secs(1),
            reveal_end: now + TimeSpan::from_secs(MAX_TICKS * 2),
            ..good.clone()
        },
        Terms {
            reveal_end: play_end(),
            ..good.clone()
        },
        Terms {
            target: Target::new(),
            ..good.clone()
        },
        Terms {
            max_steps: 0,
            ..good.clone()
        },
        Terms {
            max_steps: MAX_STEPS + 1,
            ..good.clone()
        },
        Terms {
            prize: Prize {
                amount: 0,
                ..good.prize
            },
            ..good.clone()
        },
        Terms {
            prize: Prize {
                token: Address::new(ADDRESS_NATIVE_TOKEN),
                ..good.prize
            },
            ..good.clone()
        },
        Terms {
            green_fee: -1,
            ..good.clone()
        },
    ];
    let code = register_mock_contract(&f.env);
    for (i, terms) in bad.into_iter().enumerate() {
        f.env
            .transact(|tx| {
                tx.call(&addr("sponsor")).run(AssertUnwindSafe(|| {
                    let nonce = Hash::hash(&("bad", i as u32));
                    let golf = deploy_contract(&nonce, code.as_hash());
                    let refused = GolfClient::new(&golf).try_initialize(terms);
                    assert_eq!(
                        refused.unwrap_err().try_as::<GolfError>(),
                        Some(GolfError::InvalidTerms),
                        "terms {i}"
                    );
                }))
            })
            .assert_success();
    }
    // The longest play allowed is accepted.
    let longest = Terms {
        play_end: now + TimeSpan::from_secs(MAX_TICKS),
        reveal_end: now + TimeSpan::from_secs(MAX_TICKS + 1),
        ..good
    };
    let token = f.prize;
    f.env
        .transact(|tx| {
            tx.call(&addr("sponsor")).run(AssertUnwindSafe(|| {
                ERC20Client::new(token.address()).mint(&addr("sponsor"), PRIZE);
                let golf = deploy_contract(&sha256_static!("longest"), code.as_hash());
                ERC20Client::new(token.address()).adjust_allowance(&golf, PRIZE);
                GolfClient::new(&golf).initialize(longest);
            }))
        })
        .assert_success();
}

/////////////////////// Fees and storage //////////////////////////////////////////////////////

// A golfer's first commitment pays the green fee. Two first commitments in one block cannot both
// commit, so the fee is paid once; a later commitment replaces the first, at no fee.
#[test]
fn a_golfer_pays_the_green_fee_once() {
    let golfers = ["alice"].map(String::from);
    let f = Fixture::with_storage(HELLO, &golfers, Storage::Priced);
    let fee = f.terms.green_fee;
    assert!(fee > 0);
    let (first, second) = (
        commitment_of(&f.golf, "alice", HELLO_72),
        commitment_of(&f.golf, "alice", &naive(HELLO)),
    );
    let mut a = f.pending("alice", move |c| c.commit(first));
    let mut b = f.pending("alice", move |c| c.commit(second));
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(b.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((a, b));
    f.env.advance_block();
    assert_eq!(f.native(&addr("alice")), NATIVE - fee);

    f.commit("alice", &naive(HELLO));
    f.env.advance_block();
    assert_eq!(f.native(&addr("alice")), NATIVE - fee);
    let latest = f
        .call("viewer", |c| c.commitment_of(&addr("alice")))
        .assert_return_as::<Option<Commitment>>();
    assert_eq!(latest.map(|c| c.hash), Some(second));
}

// Under the network's storage prices, green fees pay for everything golfers store. The hole never
// holds less than its sponsor sent it while it runs; when it settles, the sponsor gets back what
// is left, fees the storage did not spend included. Claims afterwards only delete, so they need
// nothing more.
#[test]
fn green_fees_pay_for_golfers_storage() {
    let golfers = names("golfer", 12);
    let f = Fixture::with_storage(HELLO, &golfers, Storage::Priced);
    let fee = f.terms.green_fee;
    let before = f.native(&f.golf);
    let sponsor = f.native(&addr("sponsor"));

    // Entries of different lengths, so that most go into leaderboard counts of their own.
    for (i, golfer) in golfers.iter().enumerate() {
        f.commit(golfer, &padded(HELLO_72, i));
        f.env.advance_block();
    }
    f.env.advance_block_at(play_end());
    for (i, golfer) in golfers.iter().enumerate() {
        f.reveal(golfer, &padded(HELLO_72, i));
    }
    f.env.advance_block();
    let during = f.native(&f.golf);
    assert!(during >= before, "{during} < {before}");

    // The fixture spent a block on allowances, so play began at tick 2.
    assert_eq!(f.settle(), winner(72, 2, 1));
    let swept = f.native(&addr("sponsor")) - sponsor;
    assert_eq!(swept, during);
    // All the hole has left is the deposit of the marker that settling deleted, which comes back
    // once it has committed.
    assert!(f.native(&f.golf) < commitment_cost(&f.env));
    assert_eq!(f.claim("golfer-0"), PRIZE);
    for golfer in &golfers {
        assert_eq!(f.native(&addr(golfer)), NATIVE - fee);
    }
}

#[test]
fn an_entry_can_be_as_long_as_a_program_may_be() {
    let golfers = ["alice"].map(String::from);
    let f = Fixture::new(HELLO, &golfers);
    let longest = padded(HELLO_72, (MAX_PROGRAM - HELLO_72.len()) / 2);
    assert_eq!(longest.len(), MAX_PROGRAM);
    f.commit("alice", &longest);
    f.env.advance_block_at(play_end());
    assert_eq!(f.reveal("alice", &longest).length as usize, MAX_PROGRAM);
}
