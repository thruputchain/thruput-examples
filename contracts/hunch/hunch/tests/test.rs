//! The survey, run natively: a panel from commitments to payouts, the phases, what lands in one
//! block, and what each call pays for.

use hunch::serum::BASIS;
use hunch::*;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// The native tokens each party starts with.
const NATIVE: i128 = 1_000_000_000;

const BOND: i128 = 1_000_000;
const REWARD: i128 = 500_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn at(secs: u64) -> TimePoint {
    start() + TimeSpan::from_secs(secs)
}

// Surveys in these tests take commitments for their first 60 seconds, and reveals for the next 30.
const REVEALS_FROM: u64 = 60;
const CLOSES_AT: u64 = 90;

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(name: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(name.as_bytes()).into())
}

fn response(answer: u32, prediction: &[u32]) -> Response {
    Response {
        answer,
        prediction: VecM(prediction.to_vec()),
    }
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every commit in these tests uses it, so every reveal checks it against the contract's
// own.
fn sealed(hunch: &ContractAddress, id: u64, panelist: &str, response: &Response) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(hunch.as_ref());
    hasher.update(id.to_be_bytes());
    hasher.update(addr(panelist).as_ref());
    hasher.update(response.answer.to_be_bytes());
    hasher.update((response.prediction.len() as u32).to_be_bytes());
    for share in response.prediction.iter() {
        hasher.update(share.to_be_bytes());
    }
    hasher.update(*salt(panelist));
    SHA256Hash::new(hasher.finalize().into())
}

fn terms(options: &[&str]) -> Terms {
    Terms {
        question: "Is Philadelphia the capital of Pennsylvania?"
            .try_into()
            .unwrap(),
        options: VecM(options.iter().map(|o| (*o).try_into().unwrap()).collect()),
        bond: BOND,
        reward: REWARD,
        reveals_from: at(REVEALS_FROM),
        closes_at: at(CLOSES_AT),
    }
}

fn panel(members: &[&str]) -> Panel {
    VecM(members.iter().map(|m| addr(m)).collect())
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _code: MockContract,
    hunch: ContractAddress,
    prices: Prices,
}

impl Fixture {
    // A contract started at `start()`, in which each of `people` holds native tokens and has
    // granted the contract an allowance on them, for bonds, rewards and fees.
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, people)
    }

    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        for who in people
            .iter()
            .map(|p| addr(p))
            .chain([founder, ADDRESS_NATIVE_TOKEN])
        {
            // The native token pays for its own balance and allowance rows, like any token.
            env.setup_grant_storage_tokens(&who, NATIVE as i64);
        }
        let prices = match storage {
            Storage::Free => Prices {
                item: 0,
                per_byte: 0,
            },
            Storage::Priced => {
                let model = env.get_current_cost_model().as_xdr();
                Prices {
                    item: model.base_data_item_cost,
                    per_byte: model.bytestring_cost_per_byte,
                }
            }
        };

        let code = register_mock_contract(&env);
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut hunch = founder;
        // Deploy and start the contract in one transaction, so nobody can start it first.
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                hunch = deploy_contract(&sha256_static!("hunch"), code.as_hash());
                // For the contract's own balance row and the storage nobody else pays for, with
                // room to spare.
                ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&hunch, NATIVE / 100);
                HunchClient::new(&hunch).initialize(prices);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in people {
            env.transact(|tx| {
                tx.call(&addr(who)).run(move || {
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&hunch, NATIVE / 2)
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _code: code,
            hunch,
            prices,
        }
    }

    // Move to `secs` seconds after the start.
    fn at(&self, secs: u64) {
        self.env.advance_block_at(at(secs));
    }

    // Run `f` against the contract as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(HunchClient) -> R) -> TransactResult {
        let hunch = self.hunch;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(HunchClient::new(&hunch))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(HunchClient) + 'static,
    ) -> MockTransactionHandler {
        let hunch = self.hunch;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(HunchClient::new(&hunch))))
            .assert_success();
        tx
    }

    // Require a call as `caller` to throw `error`.
    fn refused(&self, caller: &str, error: HunchError, f: impl FnOnce(HunchClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<HunchError>(), Some(error));
        });
    }

    // Create a survey, and move to the next block, where it can be read.
    fn create(&self, creator: &str, terms: Terms, panel: Panel) -> u64 {
        let id = self
            .call(creator, move |c| c.create(terms, panel))
            .assert_return_as();
        self.env.advance_block();
        id
    }

    fn commit(&self, who: &str, id: u64, response: &Response) {
        let digest = sealed(&self.hunch, id, who, response);
        self.call(who, move |c| c.commit(id, digest));
    }

    fn reveal(&self, who: &str, id: u64, response: &Response) {
        let (response, salt) = (response.clone(), salt(who));
        self.call(who, move |c| c.reveal(id, response, salt));
    }

    fn claim(&self, who: &str, id: u64) -> i128 {
        self.call(who, move |c| c.claim(id)).assert_return_as()
    }

    fn tally(&self, id: u64) -> TallyView {
        self.call("viewer", move |c| c.tally(id)).assert_return_as()
    }

    fn verdict(&self, id: u64) -> Option<u32> {
        self.call("viewer", move |c| c.verdict(id))
            .assert_return_as()
    }

    fn payout(&self, id: u64, who: &str) -> i128 {
        let who = addr(who);
        self.call("viewer", move |c| c.payout(id, who))
            .assert_return_as()
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        self.call("viewer", move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder)
        })
        .assert_return_as()
    }

    // Run a whole survey: everyone in `responses` commits, then those in `revealing` reveal, and
    // the survey closes. Returns its id.
    fn run(&self, responses: &[(&str, Response)], revealing: &[&str]) -> u64 {
        let members: Vec<&str> = responses.iter().map(|(who, _)| *who).collect();
        let id = self.create("creator", terms(&["Yes", "No"]), panel(&members));
        for (who, response) in responses {
            self.commit(who, id, response);
        }
        self.at(REVEALS_FROM);
        for (who, response) in responses {
            if revealing.contains(who) {
                self.reveal(who, id, response);
            }
        }
        self.at(CLOSES_AT);
        id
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

// Thirteen of twenty say Philadelphia is the capital of Pennsylvania, and expect three in four to
// agree. Seven say no, and expect seven in ten to say yes.
fn philadelphia() -> Vec<(String, Response)> {
    let yes = response(0, &[7_500, 2_500]);
    let no = response(1, &[7_000, 3_000]);
    let mut panel: Vec<(String, Response)> = names("yes", 13)
        .into_iter()
        .map(|who| (who, yes.clone()))
        .collect();
    panel.extend(names("no", 7).into_iter().map(|who| (who, no.clone())));
    panel
}

fn people(panel: &[(String, Response)], extra: &[&str]) -> Vec<String> {
    panel
        .iter()
        .map(|(who, _)| who.clone())
        .chain(extra.iter().map(|s| s.to_string()))
        .collect()
}

/////////////////////// A survey /////////////////////////////////////////////////////////////////

// The majority says yes, but "no" is more popular than anyone predicted, so the verdict is "no".
// Those who said no are paid more than their bond, by those who said yes, and the pot pays
// everyone with less than a unit each left over.
#[test]
fn the_surprisingly_popular_answer_beats_the_majority() {
    let responses = philadelphia();
    let everyone = people(&responses, &["creator"]);
    let everyone: Vec<&str> = everyone.iter().map(String::as_str).collect();
    let f = Fixture::new(&everyone);
    let responses: Vec<(&str, Response)> = responses
        .iter()
        .map(|(who, r)| (who.as_str(), r.clone()))
        .collect();
    let revealing: Vec<&str> = responses.iter().map(|(who, _)| *who).collect();
    let pot_before = f.native(&f.hunch);
    let id = f.run(&responses, &revealing);

    let tally = f.tally(id);
    assert_eq!((tally.committed, tally.revealed), (20, 20));
    assert_eq!(tally.counts[..2], [13, 7]);
    assert_eq!(f.verdict(id), Some(1), "Harrisburg is");

    let share = REWARD / 20;
    let mut paid = 0;
    for (who, response) in &responses {
        let payout = f.claim(who, id);
        assert_eq!(payout, f.payout(id, who));
        // The bond, the share of the reward, and the stake: Prelec's formula in floating point
        // gives stakes of +21,864 and -11,773, the same to within the unit lost rounding down.
        if response.answer == 1 {
            assert_eq!(payout, BOND + share + 21_864, "{who} said no, and gains");
        } else {
            assert_eq!(payout, BOND + share - 11_774, "{who} said yes, and loses");
        }
        paid += payout;
    }
    let pot = 20 * BOND + REWARD;
    assert!(paid <= pot && pot - paid < 20, "paid {paid} of {pot}");
    f.env.advance_block();
    assert_eq!(f.native(&f.hunch) - pot_before, pot - paid);
}

// A panelist who commits and does not reveal forfeits their bond, and it is shared among those
// who did. The tally and the verdict count only reveals.
#[test]
fn a_bond_not_revealed_against_is_shared_by_those_who_reveal() {
    let f = Fixture::new(&["alice", "bob", "carol", "creator"]);
    let alice = response(0, &[5_000, 5_000]);
    let bob = response(0, &[5_000, 5_000]);
    let carol = response(1, &[5_000, 5_000]);
    let id = f.run(
        &[("alice", alice), ("bob", bob), ("carol", carol)],
        &["alice", "bob"],
    );

    let tally = f.tally(id);
    assert_eq!((tally.committed, tally.revealed), (3, 2));
    // Alice and Bob agree, and predicted alike: their stakes are zero.
    assert_eq!(f.verdict(id), Some(0));
    let each = BOND + (REWARD + BOND) / 2;
    assert_eq!(f.claim("alice", id), each);
    assert_eq!(f.claim("bob", id), each);
    f.refused("carol", HunchError::NotRevealed, |c| {
        c.try_claim(id).unwrap_err()
    });
}

/////////////////////// Phases and who may call ////////////////////////////////////////////////

// Commitments are taken until the reveals begin, reveals only until the survey closes, and
// claims and the verdict only after that.
#[test]
fn each_phase_takes_only_its_own_calls() {
    let f = Fixture::new(&["alice", "bob", "creator"]);
    let id = f.create("creator", terms(&["Yes", "No"]), panel(&["alice", "bob"]));
    let alice = response(0, &[6_000, 4_000]);
    let bob = response(1, &[6_000, 4_000]);
    f.commit("alice", id, &alice);

    let early = alice.clone();
    f.refused("alice", HunchError::NotRevealing, move |c| {
        c.try_reveal(id, early, salt("alice")).unwrap_err()
    });
    f.refused("viewer", HunchError::NotClosed, |c| {
        c.try_verdict(id).unwrap_err()
    });

    f.at(REVEALS_FROM);
    let late = sealed(&f.hunch, id, "bob", &bob);
    f.refused("bob", HunchError::CommitsClosed, move |c| {
        c.try_commit(id, late).unwrap_err()
    });
    f.reveal("alice", id, &alice);
    f.refused("alice", HunchError::NotClosed, |c| {
        c.try_claim(id).unwrap_err()
    });

    f.at(CLOSES_AT);
    let again = alice.clone();
    f.refused("alice", HunchError::NotRevealing, move |c| {
        c.try_reveal(id, again, salt("alice")).unwrap_err()
    });
    assert_eq!(f.verdict(id), Some(0));
    f.claim("alice", id);
}

// Only the panel commits, each panelist once, and only their own response reveals.
#[test]
fn only_panelists_commit_once_and_reveal_their_own() {
    let f = Fixture::new(&["alice", "bob", "mallory", "creator"]);
    let id = f.create("creator", terms(&["Yes", "No"]), panel(&["alice", "bob"]));
    let alice = response(1, &[7_000, 3_000]);
    let digest = sealed(&f.hunch, id, "alice", &alice);

    f.refused("mallory", HunchError::NotOnPanel, move |c| {
        c.try_commit(id, digest).unwrap_err()
    });
    f.commit("alice", id, &alice);
    f.env.advance_block();
    f.refused("alice", HunchError::AlreadyCommitted, move |c| {
        c.try_commit(id, digest).unwrap_err()
    });
    // Bob copies Alice's commitment, hoping to reveal whatever she does.
    f.call("bob", move |c| c.commit(id, digest));

    f.at(REVEALS_FROM);
    f.reveal("alice", id, &alice);
    f.env.advance_block();
    let (copied, salt_of_alice) = (alice.clone(), salt("alice"));
    f.refused("bob", HunchError::WrongReveal, move |c| {
        c.try_reveal(id, copied, salt_of_alice).unwrap_err()
    });
    let changed = response(0, &[7_000, 3_000]);
    f.refused("alice", HunchError::NotCommitted, move |c| {
        c.try_reveal(id, changed, salt("alice")).unwrap_err()
    });
}

// A response is checked when it is revealed. One that is not a valid prediction, or whose answer
// is not an option, cannot be revealed, and its bond is lost.
#[test]
fn an_invalid_response_cannot_be_revealed() {
    let invalid = [
        response(2, &[5_000, 5_000]),
        response(0, &[0, BASIS]),
        response(0, &[5_000, 4_999]),
        response(0, &[5_000, 4_000, 1_000]),
    ];
    let f = Fixture::new(&["alice", "creator"]);
    let surveys: Vec<u64> = invalid
        .iter()
        .map(|bad| {
            let id = f.create("creator", terms(&["Yes", "No"]), panel(&["alice"]));
            f.commit("alice", id, bad);
            id
        })
        .collect();
    f.at(REVEALS_FROM);
    for (id, bad) in surveys.into_iter().zip(invalid) {
        f.refused("alice", HunchError::InvalidResponse, move |c| {
            c.try_reveal(id, bad, salt("alice")).unwrap_err()
        });
    }
}

// The creator chooses the panel, and the terms are checked.
#[test]
fn terms_and_panels_are_checked() {
    let f = Fixture::new(&["creator"]);
    let refused = |terms: Terms, panel: Panel, error: HunchError| {
        f.refused("creator", error, move |c| {
            c.try_create(terms, panel).unwrap_err()
        });
    };
    let ok = || terms(&["Yes", "No"]);
    let two = || panel(&["alice", "bob"]);

    refused(terms(&["Yes"]), two(), HunchError::InvalidTerms);
    refused(terms(&["Yes", " Yes "]), two(), HunchError::InvalidTerms);
    refused(terms(&["Yes", ""]), two(), HunchError::InvalidTerms);
    refused(
        Terms {
            question: " ".try_into().unwrap(),
            ..ok()
        },
        two(),
        HunchError::InvalidTerms,
    );
    for bond in [0, -1, MAX_BOND + 1] {
        refused(Terms { bond, ..ok() }, two(), HunchError::InvalidTerms);
    }
    refused(
        Terms { reward: -1, ..ok() },
        two(),
        HunchError::InvalidTerms,
    );
    refused(
        Terms {
            reveals_from: at(CLOSES_AT),
            ..ok()
        },
        two(),
        HunchError::InvalidTerms,
    );
    refused(
        Terms {
            reveals_from: at(0),
            ..ok()
        },
        two(),
        HunchError::InvalidTerms,
    );
    refused(ok(), panel(&[]), HunchError::InvalidPanel);
    refused(
        ok(),
        panel(&["alice", "bob", "alice"]),
        HunchError::InvalidPanel,
    );

    let options = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let id = f.create("creator", terms(&options), two());
    let creator = addr("creator");
    let survey: Survey = f.call("viewer", move |c| c.survey(id)).assert_return_as();
    assert_eq!((survey.creator, survey.panel_size), (creator, 2));
    let alice: bool = f
        .call("viewer", move |c| c.is_on_panel(id, addr("alice")))
        .assert_return_as();
    let carol: bool = f
        .call("viewer", move |c| c.is_on_panel(id, addr("carol")))
        .assert_return_as();
    assert!(alice && !carol);
}

/////////////////////// What lands in one block //////////////////////////////////////////////////

// Each commitment is its own item, and reveals only add to the tally, so a panel of forty
// commits in one block, reveals in another, and claims in a third, and nobody conflicts.
#[test]
fn forty_panelists_commit_reveal_and_claim_in_one_block_each() {
    let crowd = names("panelist", 40);
    let everyone: Vec<&str> = crowd
        .iter()
        .map(String::as_str)
        .chain(["creator"])
        .collect();
    let f = Fixture::new(&everyone);
    let id = f.create(
        "creator",
        terms(&["Yes", "No", "Unsure"]),
        panel(&everyone[..40]),
    );
    let hunch = f.hunch;
    let responses: Vec<Response> = (0..40)
        .map(|i| response(i % 3, &[3_000 + 100 * i, 2_000, 5_000 - 100 * i]))
        .collect();

    let mut committing: Vec<_> = crowd
        .iter()
        .zip(&responses)
        .map(|(who, r)| {
            let digest = sealed(&hunch, id, who, r);
            f.pending(who, move |c| c.commit(id, digest))
        })
        .collect();
    for tx in &mut committing {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(committing);

    f.at(REVEALS_FROM);
    let mut revealing: Vec<_> = crowd
        .iter()
        .zip(&responses)
        .map(|(who, r)| {
            let (r, salt) = (r.clone(), salt(who));
            f.pending(who, move |c| c.reveal(id, r, salt))
        })
        .collect();
    for tx in &mut revealing {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(revealing);

    f.at(CLOSES_AT);
    let tally = f.tally(id);
    assert_eq!((tally.committed, tally.revealed), (40, 40));
    assert_eq!(tally.counts[..3], [14, 13, 13]);

    let mut claiming: Vec<_> = crowd
        .iter()
        .map(|who| {
            f.pending(who, move |c| {
                c.claim(id);
            })
        })
        .collect();
    for tx in &mut claiming {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(claiming);
    f.env.advance_block();
    for who in &crowd {
        let entry: Option<Entry> = {
            let who = addr(who);
            f.call("viewer", move |c| c.entry(id, who))
                .assert_return_as()
        };
        assert!(matches!(entry, Some(Entry::Claimed(_))));
    }
}

// Two commitments, two reveals or two claims by one panelist in one block all find the same
// entry, and all write it. The writes are exclusive, so one of each lands.
#[test]
fn a_panelist_commits_reveals_and_claims_once_per_block() {
    let f = Fixture::new(&["alice", "creator"]);
    let id = f.create("creator", terms(&["Yes", "No"]), panel(&["alice"]));
    let alice = response(0, &[6_000, 4_000]);
    let other = response(1, &[6_000, 4_000]);
    let (first, second) = (
        sealed(&f.hunch, id, "alice", &alice),
        sealed(&f.hunch, id, "alice", &other),
    );
    let lands_once = |a: MockTransactionHandler, b: MockTransactionHandler| {
        let (mut a, mut b) = (a, b);
        assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
        assert!(
            conflicts(b.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
        );
    };

    lands_once(
        f.pending("alice", move |c| c.commit(id, first)),
        f.pending("alice", move |c| c.commit(id, second)),
    );
    f.env.advance_block();
    assert_eq!(f.tally(id).committed, 1);

    f.at(REVEALS_FROM);
    let reveal = || {
        let alice = alice.clone();
        f.pending("alice", move |c| c.reveal(id, alice, salt("alice")))
    };
    lands_once(reveal(), reveal());
    f.env.advance_block();
    assert_eq!(f.tally(id).revealed, 1);

    f.at(CLOSES_AT);
    let claim = || {
        f.pending("alice", move |c| {
            c.claim(id);
        })
    };
    lands_once(claim(), claim());
    f.env.advance_block();
    f.refused("alice", HunchError::NotRevealed, |c| {
        c.try_claim(id).unwrap_err()
    });
}

/////////////////////// The creator //////////////////////////////////////////////////////////////

// If nobody reveals, there is no verdict and nobody to pay, so the creator takes back the reward
// and the bonds. Only the creator, and only once.
#[test]
fn a_survey_nobody_revealed_in_returns_to_its_creator() {
    let f = Fixture::new(&["alice", "bob", "creator"]);
    let id = f.run(&[("alice", response(0, &[5_000, 5_000]))], &[]);
    assert_eq!(f.verdict(id), None);
    f.refused("bob", HunchError::NotCreator, |c| {
        c.try_reclaim(id).unwrap_err()
    });
    let before = f.native(&addr("creator"));
    let amount: i128 = f.call("creator", move |c| c.reclaim(id)).assert_return_as();
    assert_eq!(amount, REWARD + BOND);
    f.env.advance_block();
    assert_eq!(f.native(&addr("creator")) - before, amount);
    f.refused("creator", HunchError::NothingToReclaim, |c| {
        c.try_reclaim(id).unwrap_err()
    });
}

// Where anyone revealed, the pot is theirs.
#[test]
fn a_creator_cannot_reclaim_what_the_panel_earned() {
    let f = Fixture::new(&["alice", "creator"]);
    let alice = response(0, &[5_000, 5_000]);
    let id = f.run(&[("alice", alice)], &["alice"]);
    f.refused("creator", HunchError::NothingToReclaim, |c| {
        c.try_reclaim(id).unwrap_err()
    });
    assert_eq!(f.claim("alice", id), BOND + REWARD);
}

/////////////////////// Storage //////////////////////////////////////////////////////////////////

// With storage priced, the creator pays for the survey, its panel and its tally, and each
// panelist for their entry, on top of the reward and the bonds. After a whole survey, the
// contract holds at least what it started with: the fees paid for what it stores, and the
// payouts did not exceed the pot.
#[test]
fn callers_pay_for_what_they_store() {
    let members = ["alice", "bob", "carol"];
    let f = Fixture::with(Storage::Priced, &["alice", "bob", "carol", "creator"]);
    assert!(f.prices.item > 0 && f.prices.per_byte > 0);
    let before = |who: &str| f.native(&addr(who));
    let (creator, alice) = (before("creator"), before("alice"));
    let contract = f.native(&f.hunch);

    let responses = [
        ("alice", response(0, &[5_000, 5_000])),
        ("bob", response(1, &[5_000, 5_000])),
        ("carol", response(1, &[4_000, 6_000])),
    ];
    let id = f.run(&responses, &members);
    assert_eq!(
        creator - f.native(&addr("creator")),
        REWARD + f.prices.creation(2, 3)
    );
    assert_eq!(alice - f.native(&addr("alice")), BOND + f.prices.entry());
    for who in members {
        f.claim(who, id);
    }
    f.env.advance_block();
    assert!(f.native(&f.hunch) >= contract);
}

// The fees are for the largest values the contract stores.
#[test]
fn stored_values_fit_their_fees() {
    let longest = |n: usize| "x".repeat(n);
    let survey = Survey {
        creator: addr("creator"),
        panel_size: MAX_PANEL,
        terms: Terms {
            question: longest(200).as_str().try_into().unwrap(),
            options: VecM(
                (0..8)
                    .map(|i| format!("{i}{}", longest(39)).as_str().try_into().unwrap())
                    .collect(),
            ),
            bond: MAX_BOND,
            reward: MAX_REWARD,
            reveals_from: TimePoint::new(u64::MAX - 1),
            closes_at: TimePoint::new(u64::MAX),
        },
    };
    assert_eq!(encode_xdr(&survey).unwrap().len(), SURVEY_BYTES as usize);
    // A commitment is the largest entry. A response's numbers are small, and take a byte or two
    // each.
    assert_eq!(
        encode_xdr(&Entry::Committed(salt("x"))).unwrap().len(),
        ENTRY_BYTES as usize
    );
    let full = response(7, &[1_250; 8]);
    assert!(encode_xdr(&Entry::Claimed(full)).unwrap().len() < ENTRY_BYTES as usize);
    assert_eq!(encode_xdr(&true).unwrap().len(), FLAG_BYTES as usize);
}
