use divvy::market::{ONE, PPM};
use divvy::*;
use erc20::ERC20Client;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn reports_close() -> TimePoint {
    start() + TimeSpan::from_secs(1_000)
}

fn reveals_close() -> TimePoint {
    start() + TimeSpan::from_secs(2_000)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(member: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(member.as_bytes()).into())
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every commit in these tests checks it against the contract's own.
fn commitment_of(divvy: &ContractAddress, member: &str, report: &[u32]) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(divvy.as_ref());
    hasher.update(addr(member).as_ref());
    hasher.update(*salt(member));
    for value in report {
        hasher.update(value.to_be_bytes());
    }
    SHA256Hash::new(hasher.finalize().into())
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with the
// founder paying for everything the divvy stores.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    divvy_code: MockContract,
    // Held so that the token's mock stays registered.
    _token_code: MockContract,
    divvy: ContractAddress,
    tokens: Vec<ContractAddress>,
    terms: Terms,
}

impl Fixture {
    fn new(members: &[(&str, u32)], pots: &[i128]) -> Self {
        Self::with(Storage::Free, members, pots)
    }

    // A divvy started at `start()` among `members`, each with their shares, and a token for each
    // of `pots`, of which the founder sends the divvy that much once it has started.
    fn with(storage: Storage, members: &[(&str, u32)], pots: &[i128]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let storage_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance rows, like any token.
                let people = members.iter().map(|(name, _)| addr(name));
                for who in people.chain([founder, ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(&who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                storage_needed(
                    members.len() as u32,
                    prices.base_data_item_cost,
                    prices.bytestring_cost_per_byte,
                )
            }
        };

        // The tokens, a block before the divvy starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut tokens = Vec::new();
        for (index, pot) in pots.iter().enumerate() {
            let mut token = founder;
            env.transact(|tx| {
                tx.call(&founder).run(AssertUnwindSafe(|| {
                    let nonce = SHA256Hash::new(Sha256::digest([index as u8]).into());
                    token = deploy_contract(&nonce, token_code.as_hash());
                    if storage == Storage::Priced {
                        native.transfer(&token, NATIVE / 10);
                    }
                    ERC20Client::new(&token).initialize(&founder);
                    ERC20Client::new(&token).mint(&founder, 10 * pot);
                }))
            })
            .assert_success();
            tokens.push(token);
        }

        let terms = Terms {
            members: VecM(
                members
                    .iter()
                    .map(|(name, shares)| Member {
                        address: addr(name),
                        shares: *shares,
                    })
                    .collect(),
            ),
            tokens: VecM(tokens.iter().map(|t| Address::new(*t)).collect()),
            reports_close: reports_close(),
            reveals_close: reveals_close(),
        };

        // Deploy and start the divvy in one transaction, so nobody can start it first. Then the
        // founder sends it the pot, with plain transfers.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut divvy = founder;
        let started = terms.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                divvy = deploy_contract(&sha256_static!("divvy"), code.as_hash());
                if storage_fee > 0 {
                    native.transfer(&divvy, storage_fee);
                }
                DivvyClient::new(&divvy).initialize(started);
                for (token, pot) in tokens.iter().zip(pots) {
                    ERC20Client::new(token).transfer(&divvy, *pot);
                }
            }))
        })
        .assert_success();
        env.advance_block();

        Self {
            env,
            divvy_code: code,
            _token_code: token_code,
            divvy,
            tokens,
            terms,
        }
    }

    // Run `f` against the divvy as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(DivvyClient) -> R) -> TransactResult {
        let divvy = self.divvy;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(DivvyClient::new(&divvy))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(DivvyClient) + 'static,
    ) -> MockTransactionHandler {
        let divvy = self.divvy;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(DivvyClient::new(&divvy))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: DivvyError, f: impl FnOnce(DivvyClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<DivvyError>(), Some(error));
        });
    }

    // Commit, as `member`, to `report`. Checks the commitment against the contract's.
    fn commit(&self, member: &str, report: &[u32]) {
        let (divvy, who, salt) = (self.divvy, addr(member), salt(member));
        let hash = commitment_of(&divvy, member, report);
        let values = VecM(report.to_vec());
        self.call(member, move |c| {
            assert_eq!(commitment(&divvy, &who, &salt, &values), hash);
            c.commit(hash)
        });
        self.env.advance_block();
    }

    fn reveal(&self, member: &str, report: &[u32]) {
        let (values, salt) = (VecM(report.to_vec()), salt(member));
        self.call(member, move |c| c.reveal(values, salt));
        self.env.advance_block();
    }

    fn reveal_refused(&self, member: &str, report: &[u32], error: DivvyError) {
        let (values, salt) = (VecM(report.to_vec()), salt(member));
        self.refused(member, error, move |c| {
            c.try_reveal(values, salt).unwrap_err()
        });
    }

    fn close_reports(&self) {
        self.env.advance_block_at(reports_close());
    }

    fn close_reveals(&self) {
        self.env.advance_block_at(reveals_close());
    }

    // Each of `reports` commits, and reveals once reports close; then reveals close.
    fn run_reports(&self, reports: &[(&str, &[u32])]) {
        for (member, report) in reports {
            self.commit(member, report);
        }
        self.close_reports();
        for (member, report) in reports {
            self.reveal(member, report);
        }
        self.close_reveals();
    }

    fn settle(&self) -> Outcome {
        let outcome = self
            .call("anyone", |c| c.settle())
            .assert_return_as::<Outcome>();
        self.env.advance_block();
        outcome
    }

    fn claim(&self, member: &str) -> Vec<i128> {
        let paid = self
            .call(member, |c| c.claim())
            .assert_return_as::<Amounts>();
        self.env.advance_block();
        paid.to_vec()
    }

    fn account(&self, member: &str) -> Account {
        let who = addr(member);
        self.call("viewer", move |c| c.account(who))
            .assert_return_as::<Option<Account>>()
            .unwrap()
    }

    fn outcome(&self) -> Option<Outcome> {
        self.call("viewer", |c| c.outcome())
            .assert_return_as::<Option<Outcome>>()
    }

    fn balance(&self, token: usize, holder: &ContractAddress) -> i128 {
        let (token, holder) = (self.tokens[token], *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // What `member` holds of each token.
    fn holdings(&self, member: &str) -> Vec<i128> {
        (0..self.tokens.len())
            .map(|token| self.balance(token, &addr(member)))
            .collect()
    }

    // `sender` sends the divvy `amount` more of token `token`.
    fn deposit(&self, sender: &str, token: usize, amount: i128) {
        let (token, divvy) = (self.tokens[token], self.divvy);
        self.env
            .transact(|tx| {
                tx.call(&addr(sender)).run(move || {
                    ERC20Client::new(&token).transfer(&divvy, amount);
                })
            })
            .assert_success();
        self.env.advance_block();
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.call("viewer", |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(holder)
        })
        .assert_return_as::<i128>()
    }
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

// What `holding` of each token is worth by `report`, as a fraction of `pots`, in parts per
// million of the member's value for all of every pot.
fn worth(report: &[u32], holding: &[i128], pots: &[i128]) -> u64 {
    let everything: f64 = report.iter().map(|v| *v as f64).sum();
    let got: f64 = report
        .iter()
        .zip(holding.iter().zip(pots))
        .map(|(v, (h, p))| *v as f64 * *h as f64 / *p as f64)
        .sum();
    (got / everything * PPM as f64).round() as u64
}

/////////////////////// A whole divvy /////////////////////////////////////////////////////////////

// A DAO winds down with a treasury of three tokens: a stablecoin, its governance token, and an
// art token. Alice wants to cash out, Bob believes in the DAO, Carol collects art, and Dave values
// all three alike.
//
// Pro-rata would give each a quarter of every token: by their own reports, a quarter of the
// value of everything. The divvy gives Alice most of the stablecoin, Bob most of the governance
// token, and Carol the art. Each of them gets much more than a quarter of what everything is worth
// to them, and Dave, who does not mind, still gets more than his quarter. Nobody would swap with
// anybody.
#[test]
fn a_dao_winds_down() {
    let pots = [1_000_000, 500_000, 100];
    let members = [("alice", 1), ("bob", 1), ("carol", 1), ("dave", 1)];
    let reports: [(&str, &[u32]); 4] = [
        ("alice", &[100, 10, 0]),
        ("bob", &[20, 100, 5]),
        ("carol", &[10, 10, 100]),
        ("dave", &[50, 50, 50]),
    ];
    let f = Fixture::new(&members, &pots);
    f.run_reports(&reports);
    let outcome = f.settle();
    assert_eq!(outcome.buyers, 4);
    assert!(outcome.worst_envy_ppm < 100, "{outcome:?}");
    assert!(outcome.worst_share_ppm >= PPM - 1, "{outcome:?}");

    for (member, report) in &reports {
        let paid = f.claim(member);
        assert_eq!(f.holdings(member), paid);
        let share = worth(report, &paid, &pots);
        println!("{member}: {paid:?}, {share} ppm of everything, by their report");
        assert!(share >= PPM / 4, "{member}: {share}");
    }
    // Everything is paid out, but for a unit of rounding a member.
    for (token, pot) in pots.iter().enumerate() {
        let left = f.balance(token, &f.divvy);
        assert!((0..4).contains(&left), "{left} of {pot}");
    }
}

// A member who reveals nothing gets their pro-rata part of every token, and the market splits the
// rest among the members who revealed.
#[test]
fn a_member_who_reveals_nothing_is_split_pro_rata() {
    let pots = [3_000, 6_000];
    let f = Fixture::new(&[("alice", 1), ("bob", 1), ("carol", 1)], &pots);
    // Carol commits but never reveals.
    f.commit("carol", &[1, 1]);
    f.run_reports(&[("alice", &[3, 1]), ("bob", &[1, 3])]);
    let outcome = f.settle();
    assert_eq!(outcome.buyers, 2);

    // Each part rounds down, to the unit.
    assert_eq!(f.claim("carol"), [999, 1_999]);
    // Alice and Bob split the other two thirds: Alice takes the first token, Bob the second.
    assert_eq!(f.claim("alice"), [1_999, 0]);
    assert_eq!(f.claim("bob"), [0, 3_999]);
}

// With no reports at all, everybody is split pro-rata, by shares.
#[test]
fn without_reports_everybody_is_split_pro_rata() {
    let f = Fixture::new(&[("alice", 1), ("bob", 3)], &[400, 1_000]);
    f.close_reveals();
    let outcome = f.settle();
    assert_eq!(
        outcome,
        Outcome {
            buyers: 0,
            rounds: 0,
            worst_envy_ppm: 0,
            worst_share_ppm: PPM,
        }
    );
    assert_eq!(f.claim("alice"), [100, 250]);
    assert_eq!(f.claim("bob"), [300, 750]);
}

// A token no buyer values has no price in the market: everybody gets their pro-rata part of it.
#[test]
fn a_token_nobody_values_is_split_pro_rata() {
    let f = Fixture::new(&[("alice", 1), ("bob", 1)], &[1_000, 1_000]);
    f.run_reports(&[("alice", &[1, 0]), ("bob", &[1, 0])]);
    f.settle();
    assert_eq!(f.claim("alice"), [500, 500]);
    assert_eq!(f.claim("bob"), [500, 500]);
}

// Tokens that reach the divvy after it settles are split in the same parts: a member claims again,
// and is paid their part of what arrived.
#[test]
fn tokens_that_arrive_later_are_split_the_same_way() {
    let f = Fixture::new(&[("alice", 1), ("bob", 3)], &[1_000, 1_000]);
    f.run_reports(&[("alice", &[1, 0]), ("bob", &[1, 1])]);
    f.settle();
    let alice = f.account("alice").fractions;
    let bob = f.account("bob").fractions;
    // Alice values only the first token, and Bob both alike, so both cost the same: Alice's
    // quarter of the budget buys half the first token, and Bob takes the rest.
    assert_eq!(*alice, [ONE / 2, 0]);
    assert_eq!(*bob, [ONE / 2, ONE]);

    assert_eq!(f.claim("alice"), [500, 0]);
    f.deposit("founder", 0, 400);
    f.deposit("founder", 1, 100);
    assert_eq!(f.claim("alice"), [200, 0]);
    assert_eq!(f.claim("bob"), [700, 1_100]);
    assert_eq!(f.claim("bob"), [0, 0]);
    assert_eq!(f.balance(0, &f.divvy), 0);
}

// A token may pass through a divvy without limit: a member's lifetime totals have 256 bits, and
// outgrow no token. Alice, alone, claims a tenth of the most a token can hold and gives it back,
// eleven times: more than the token could ever hold at once has passed through, and she is paid
// every time.
#[test]
fn tokens_pass_through_without_limit() {
    let pot = i128::MAX / 10;
    let f = Fixture::new(&[("alice", 1)], &[pot]);
    f.close_reveals();
    f.settle();
    for _ in 0..11 {
        assert_eq!(f.claim("alice"), [pot]);
        f.deposit("alice", 0, pot);
    }
    let claimed = f.account("alice").claimed[0];
    assert_eq!(claimed, U256::from(11 * (pot as u128)));
    assert!(claimed > U256::from(i128::MAX as u128));
}

/////////////////////// Reports ///////////////////////////////////////////////////////////////////

// A report is sealed until reports close, and revealed after: the reveal must match the
// commitment, have a value for each token, not all zero, and come once.
#[test]
fn a_reveal_must_match_its_commitment() {
    let f = Fixture::new(&[("alice", 1), ("bob", 1)], &[10, 10]);
    // Alice changes her mind: the last commitment stands.
    f.commit("alice", &[1, 2]);
    f.commit("alice", &[2, 1]);
    f.commit("bob", &[0, 0]);
    f.reveal_refused("alice", &[2, 1], DivvyError::NotRevealing);
    f.close_reports();

    f.reveal_refused("alice", &[1, 2], DivvyError::WrongReveal);
    f.reveal_refused("alice", &[2, 1, 0], DivvyError::InvalidReport);
    f.reveal_refused("bob", &[0, 0], DivvyError::InvalidReport);
    f.refused("alice", DivvyError::WrongReveal, |c| {
        c.try_reveal(VecM(vec![2, 1]), salt("bob")).unwrap_err()
    });
    f.reveal("alice", &[2, 1]);
    f.reveal_refused("alice", &[2, 1], DivvyError::AlreadyRevealed);
    let who = addr("alice");
    let report = f
        .call("viewer", move |c| c.report(who))
        .assert_return_as::<Option<Report>>();
    assert_eq!(report.unwrap().to_vec(), [2, 1]);

    f.reveal_refused("carol", &[2, 1], DivvyError::NotMember);
    f.close_reveals();
    f.reveal_refused("alice", &[2, 1], DivvyError::NotRevealing);
}

// Only members report, and only before reports close.
#[test]
fn only_members_commit_and_only_in_time() {
    let f = Fixture::new(&[("alice", 1)], &[10]);
    let hash = SHA256Hash::new([1; 32]);
    f.refused("mallory", DivvyError::NotMember, move |c| {
        c.try_commit(hash).unwrap_err()
    });
    f.close_reports();
    f.refused("alice", DivvyError::ReportsClosed, move |c| {
        c.try_commit(hash).unwrap_err()
    });
    f.reveal_refused("alice", &[1], DivvyError::NotCommitted);
}

// Thirty-two members commit in one block, and reveal in the next: each writes only its own
// report, so all of them land.
#[test]
fn every_member_reports_in_one_block() {
    let crowd = names("member", MAX_MEMBERS);
    let members: Vec<(&str, u32)> = crowd.iter().map(|m| (m.as_str(), 1)).collect();
    let f = Fixture::new(&members, &[1_000; MAX_TOKENS]);
    let report = |i: usize| -> Vec<u32> { (0..MAX_TOKENS).map(|t| (1 + i * t) as u32).collect() };

    let mut txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(i, member)| {
            let hash = commitment_of(&f.divvy, member, &report(i));
            f.pending(member, move |c| c.commit(hash))
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.close_reports();

    let mut txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(i, member)| {
            let (values, salt) = (VecM(report(i)), salt(member));
            f.pending(member, move |c| c.reveal(values, salt))
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.close_reveals();
    assert_eq!(f.settle().buyers, MAX_MEMBERS as u32);
}

/////////////////////// Settling and claims ///////////////////////////////////////////////////////

// Settling waits for reveals to close, and runs once: of two settlements in one block, which both
// found none, one lands.
#[test]
fn the_divvy_settles_once_after_reveals_close() {
    let f = Fixture::new(&[("alice", 1), ("bob", 1)], &[10]);
    f.refused("anyone", DivvyError::RevealsOpen, |c| {
        c.try_settle().unwrap_err()
    });
    f.refused("alice", DivvyError::NotSettled, |c| {
        c.try_claim().unwrap_err()
    });
    assert_eq!(f.outcome(), None);
    f.close_reveals();

    let mut first = f.pending("anyone", |c| {
        c.settle();
    });
    let mut second = f.pending("someone", |c| {
        c.settle();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();

    assert_eq!(f.outcome().unwrap().buyers, 0);
    f.refused("anyone", DivvyError::AlreadySettled, |c| {
        c.try_settle().unwrap_err()
    });
    f.refused("mallory", DivvyError::NotMember, |c| {
        c.try_claim().unwrap_err()
    });
}

// Every member claims in one block. Each claim writes its own account, takes from the divvy's
// balance of each token, which every claim reads as the block began, and adds to the running
// total paid, and additions merge. So all thirty-two land, and between them they take the whole
// pot.
#[test]
fn every_member_claims_in_one_block() {
    let crowd = names("member", MAX_MEMBERS);
    let members: Vec<(&str, u32)> = crowd
        .iter()
        .enumerate()
        .map(|(i, m)| (m.as_str(), 1 + i as u32))
        .collect();
    let pots = [1_000_000; MAX_TOKENS];
    let f = Fixture::new(&members, &pots);
    let reports: Vec<Vec<u32>> = (0..MAX_MEMBERS)
        .map(|i| {
            (0..MAX_TOKENS)
                .map(|t| (1 + (i * 31 + t * 17) % 50) as u32)
                .collect()
        })
        .collect();
    let named: Vec<(&str, &[u32])> = crowd
        .iter()
        .zip(&reports)
        .map(|(m, r)| (m.as_str(), r.as_slice()))
        .collect();
    f.run_reports(&named);
    let outcome = f.settle();
    println!("{outcome:?}");

    let mut txs: Vec<_> = crowd
        .iter()
        .map(|member| {
            f.pending(member, |c| {
                c.claim();
            })
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();

    for (token, pot) in pots.iter().enumerate() {
        let paid: i128 = crowd.iter().map(|m| f.balance(token, &addr(m))).sum();
        assert!(pot - paid < MAX_MEMBERS as i128, "{paid} of {pot}");
        assert_eq!(f.balance(token, &f.divvy), pot - paid);
    }
}

// Two claims by one member in one block read the same account, and would both pay out. The account
// is written exclusively: one lands, and the other conflicts.
#[test]
fn two_claims_by_one_member_in_one_block_conflict() {
    let f = Fixture::new(&[("alice", 1), ("bob", 1)], &[1_000]);
    f.close_reveals();
    f.settle();
    let mut first = f.pending("alice", |c| {
        c.claim();
    });
    let mut second = f.pending("alice", |c| {
        c.claim();
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.holdings("alice"), [500]);
    assert_eq!(f.claim("bob"), [500]);
}

// A token that says the divvy holds a thousand, and refuses every transfer, as a paused token
// would. It answers on the ERC20 interface's entrypoints, and keeps no state: an impl with no
// `self` registers beside the divvy's without counting as a second contract.
pub struct RefusingToken;

#[contract_exception]
pub enum RefusingTokenError {
    Paused = 1,
}

#[contract(
    interface = "ERC20",
    version = "0.1.0",
    client = RefusingTokenClient,
    throws = RefusingTokenError
)]
impl RefusingToken {
    pub fn get_balance_of(_holder: &ContractAddress) -> i128 {
        1_000
    }

    pub fn transfer(_receiver: &ContractAddress, _amount: i128) {
        throw(RefusingTokenError::Paused)
    }
}

// Beside a good token, a token that refuses the transfer, and one that cannot say what the divvy
// holds, here an address with no contract. The claim pays the good token, and the others owe
// nothing now and hold up nothing: the refused amount is still owed.
#[test]
fn a_broken_token_holds_up_no_other() {
    let f = Fixture::new(&[("alice", 1)], &[1_000]);
    let refusing =
        ContractHash::<RefusingTokenClient>::of_mock(&f.env.register_mock(RefusingToken::__mock));
    let founder = addr("founder");
    let code = f.divvy_code.as_hash();
    let (mut terms, good) = (f.terms.clone(), f.tokens[0]);
    let mut divvy = founder;
    f.env
        .transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                let refusing = refusing.deploy(&DeployNonce::new(sha256_static!("refusing")));
                terms.tokens.0.push(Address::new(*refusing));
                terms.tokens.0.push(Address::new(addr("no token here")));
                divvy = deploy_contract(&sha256_static!("another divvy"), code);
                DivvyClient::new(&divvy).initialize(terms);
                ERC20Client::new(&good).transfer(&divvy, 600);
            }))
        })
        .assert_success();
    f.close_reveals();

    let alice = addr("alice");
    let (paid, account, owed) = f
        .call("alice", move |_| {
            let client = DivvyClient::new(&divvy);
            client.settle();
            let paid = client.claim();
            (paid, client.account(alice).unwrap(), client.owed(alice))
        })
        .assert_return_as::<(Amounts, Account, Amounts)>();
    assert_eq!(paid.to_vec(), [600, 0, 0]);
    assert_eq!(
        account.claimed.to_vec(),
        [U256::from(600), U256::ZERO, U256::ZERO]
    );
    assert_eq!(owed.to_vec(), [0, 1_000, 0]);
}

/////////////////////// Terms /////////////////////////////////////////////////////////////////////

#[test]
fn a_divvy_starts_once_on_terms_it_can_run() {
    let f = Fixture::new(&[("alice", 1), ("bob", 2)], &[10, 20]);
    let good = f.terms.clone();
    let token = good.tokens[0];
    let alice = good.members[0];
    let mut bad = Vec::new();
    let mut add = |change: &dyn Fn(&mut Terms)| {
        let mut terms = good.clone();
        change(&mut terms);
        bad.push(terms);
    };
    add(&|t| t.members.0.clear());
    add(&|t| t.tokens.0.clear());
    add(&|t| t.members.0.push(alice));
    add(&|t| t.members.0[1].shares = 0);
    add(&|t| t.members.0[1].address = ContractAddress::default());
    add(&|t| t.tokens.0.push(token));
    add(&|t| t.tokens.0.push(Address::new(ADDRESS_NATIVE_TOKEN)));
    add(&|t| t.tokens.0.push(Address::new(ContractAddress::default())));
    add(&|t| t.reports_close = start());
    add(&|t| t.reveals_close = t.reports_close);

    let code = f.divvy_code.as_hash();
    for (i, terms) in bad.into_iter().enumerate() {
        let result = f.env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let nonce = SHA256Hash::new(Sha256::digest([0xd1, i as u8]).into());
                let divvy = deploy_contract(&nonce, code);
                let error = DivvyClient::new(&divvy).try_initialize(terms).unwrap_err();
                assert_eq!(error.try_as::<DivvyError>(), Some(DivvyError::InvalidTerms));
            }))
        });
        result.assert_success();
    }
    f.refused("founder", DivvyError::AlreadyInitialized, move |c| {
        c.try_initialize(good).unwrap_err()
    });
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

// The item sizes `storage_needed` counts on are the largest each item takes.
#[test]
fn the_largest_items_fit_their_sizes() {
    let wide = ContractAddress::from([0xff; 32]);
    let terms = Terms {
        members: VecM(
            (0..MAX_MEMBERS)
                .map(|_| Member {
                    address: wide,
                    shares: u32::MAX,
                })
                .collect(),
        ),
        tokens: VecM(vec![Address::new(wide); MAX_TOKENS]),
        reports_close: TimePoint::new(u64::MAX),
        reveals_close: TimePoint::new(u64::MAX),
    };
    assert_eq!(encode_xdr(&terms).unwrap().len(), TERMS_BYTES as usize);
    let report: Report = VecM(vec![u32::MAX; MAX_TOKENS]);
    assert_eq!(encode_xdr(&report).unwrap().len(), REPORT_BYTES as usize);
    let account = Account {
        fractions: VecM(vec![u64::MAX; MAX_TOKENS]),
        claimed: VecM(vec![U256::MAX; MAX_TOKENS]),
    };
    assert_eq!(encode_xdr(&account).unwrap().len(), ACCOUNT_BYTES as usize);
    let outcome = Outcome {
        buyers: u32::MAX,
        rounds: u32::MAX,
        worst_envy_ppm: u64::MAX,
        worst_share_ppm: u64::MAX,
    };
    assert_eq!(encode_xdr(&outcome).unwrap().len(), OUTCOME_BYTES as usize);
    let hash = SHA256Hash::new([0xff; 32]);
    assert_eq!(encode_xdr(&hash).unwrap().len(), COMMITMENT_BYTES as usize);
}

// With storage priced, the founder pays for everything the divvy stores, up front, and members
// pay nothing: not to commit, even again, nor to reveal or claim.
#[test]
fn the_founder_pays_for_everything_the_divvy_stores() {
    let members = [("alice", 1), ("bob", 1), ("carol", 1)];
    let f = Fixture::with(Storage::Priced, &members, &[1_000, 2_000]);
    let before: Vec<i128> = members.iter().map(|(m, _)| f.native(&addr(m))).collect();
    let divvy = f.native(&f.divvy);
    assert!(divvy > 0);

    // Alice changes her mind five times, in five blocks, and pays nothing for it.
    for i in 0..5 {
        f.commit("alice", &[1 + i, 2]);
    }
    f.run_reports(&[("alice", &[1, 2]), ("bob", &[2, 1]), ("carol", &[1, 1])]);
    f.settle();
    for (member, _) in &members {
        f.claim(member);
        f.claim(member);
    }
    let after: Vec<i128> = members.iter().map(|(m, _)| f.native(&addr(m))).collect();
    assert_eq!(before, after);
    // The divvy paid for it all, and had enough: a write it could not pay for would have failed.
    let spent = divvy - f.native(&f.divvy);
    assert!(spent > 0 && spent <= divvy, "{spent} of {divvy}");
}
