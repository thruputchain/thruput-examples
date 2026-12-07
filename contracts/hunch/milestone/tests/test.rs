//! Grants released by a survey's verdict, run natively against the Hunch contract.

use hunch::{HunchClient, HunchError, Panel, Prices, Response, Terms, commitment};
use milestone::*;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const NATIVE: i128 = 1_000_000_000;
const GRANT: i128 = 50_000_000;

// The survey takes commitments for its first 60 seconds, and reveals for the next 30.
const REVEALS_FROM: u64 = 60;
const CLOSES_AT: u64 = 90;

// Option 0: the milestone was met. Option 1: it was not.
const MET: u32 = 0;
const NOT_MET: u32 = 1;

const PANEL: [&str; 3] = ["ana", "ben", "cy"];

fn at(secs: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000 + secs)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn salt(name: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(name.as_bytes()).into())
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: (MockContract, MockContract),
    hunch: ContractAddress,
    milestone: ContractAddress,
    prices: Prices,
}

impl Fixture {
    // A Hunch contract and a Milestone contract bound to it, with storage priced. The funder,
    // the panel and the survey's creator hold native tokens, and have granted both contracts an
    // allowance on them.
    fn new() -> Self {
        let env = TestEnvironment::default();
        let founder = addr("founder");
        let people = ["funder", "creator", "ana", "ben", "cy"];
        // The team holds native tokens already, so a grant pays it in full rather than for a
        // new balance row.
        for who in
            people
                .iter()
                .map(|p| addr(p))
                .chain([founder, addr("team"), ADDRESS_NATIVE_TOKEN])
        {
            env.setup_grant_storage_tokens(&who, NATIVE as i64);
        }
        let model = env.get_current_cost_model().as_xdr();
        let prices = Prices {
            item: model.base_data_item_cost,
            per_byte: model.bytestring_cost_per_byte,
        };

        let codes = (
            hunch::register_mock_contract(&env),
            milestone::register_mock_contract(&env),
        );
        env.advance_block_at(at(0));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let (mut hunch, mut milestone) = (founder, founder);
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                hunch = deploy_contract(&sha256_static!("hunch"), codes.0.as_hash());
                milestone = deploy_contract(&sha256_static!("milestone"), codes.1.as_hash());
                let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
                native.transfer(&hunch, NATIVE / 100);
                native.transfer(&milestone, NATIVE / 100);
                HunchClient::new(&hunch).initialize(prices);
                MilestoneClient::new(&milestone).initialize(Address::new(hunch));
            }))
        })
        .assert_success();
        env.advance_block();

        for who in people {
            env.transact(|tx| {
                tx.call(&addr(who)).run(move || {
                    let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
                    native.adjust_allowance(&hunch, NATIVE / 4);
                    native.adjust_allowance(&milestone, NATIVE / 4);
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: codes,
            hunch,
            milestone,
            prices,
        }
    }

    fn at(&self, secs: u64) {
        self.env.advance_block_at(at(secs));
    }

    // Run `f` against the Hunch contract as `caller`, require it to succeed, and return what it
    // returned.
    fn hunch<R: WriteXDR + ReadXDROwned>(
        &self,
        caller: &str,
        f: impl FnOnce(HunchClient) -> R,
    ) -> R {
        let hunch = self.hunch;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(HunchClient::new(&hunch))))
        });
        result.assert_success();
        result.assert_return_as()
    }

    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(MilestoneClient) -> R,
    ) -> TransactResult {
        let milestone = self.milestone;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(MilestoneClient::new(&milestone))))
        });
        result.assert_success();
        result
    }

    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(MilestoneClient) + 'static,
    ) -> MockTransactionHandler {
        let milestone = self.milestone;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || {
                f(MilestoneClient::new(&milestone))
            }))
            .assert_success();
        tx
    }

    // Require a call as `caller` to throw `error`.
    fn refused<E: Exn + ReadXDROwned + PartialEq + core::fmt::Debug>(
        &self,
        caller: &str,
        error: E,
        f: impl FnOnce(MilestoneClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<E>(), Some(error));
        });
    }

    // A survey asking the panel whether the milestone was met, in the block after it was
    // created.
    fn survey(&self) -> u64 {
        let terms = Terms {
            question: "Did the team ship the audited release by June?"
                .try_into()
                .unwrap(),
            options: VecM(vec![
                "Met".try_into().unwrap(),
                "Not met".try_into().unwrap(),
            ]),
            bond: 1_000_000,
            reward: 0,
            reveals_from: at(REVEALS_FROM),
            closes_at: at(CLOSES_AT),
        };
        let panel: Panel = VecM(PANEL.iter().map(|p| addr(p)).collect());
        let id = self.hunch("creator", move |c| c.create(terms, panel));
        self.env.advance_block();
        id
    }

    fn grant(&self, survey: u64, met: u32) -> u64 {
        let recipient = addr("team");
        let id = self
            .call("funder", move |c| c.create(recipient, survey, met, GRANT))
            .assert_return_as();
        self.env.advance_block();
        id
    }

    // Each panelist answers `answers[i]`, and predicts an even split. The survey then closes.
    fn answer(&self, survey: u64, answers: [Option<u32>; 3]) {
        let responses: Vec<(&str, Response)> = PANEL
            .iter()
            .zip(answers)
            .filter_map(|(who, answer)| {
                answer.map(|answer| {
                    (
                        *who,
                        Response {
                            answer,
                            prediction: VecM(vec![5_000, 5_000]),
                        },
                    )
                })
            })
            .collect();
        for (who, response) in &responses {
            let sealed = commitment(&self.hunch, survey, &addr(who), response, &salt(who));
            self.hunch(who, move |c| c.commit(survey, sealed));
        }
        self.at(REVEALS_FROM);
        for (who, response) in responses {
            self.hunch(who, move |c| c.reveal(survey, response, salt(who)));
        }
        self.at(CLOSES_AT);
    }

    fn settle(&self, id: u64) -> ContractAddress {
        self.call("anyone", move |c| c.settle(id))
            .assert_return_as()
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        let result = self.env.transact(|tx| {
            tx.call(&addr("viewer"))
                .run(move || ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder))
        });
        result.assert_success();
        result.assert_return_as()
    }
}

// Two of three say the milestone was met, as all predicted: the panel's verdict is "met", and the
// grant goes to the team.
#[test]
fn a_milestone_the_panel_says_was_met_pays_the_recipient() {
    let f = Fixture::new();
    let survey = f.survey();
    let id = f.grant(survey, MET);
    let before = f.native(&addr("team"));
    f.answer(survey, [Some(MET), Some(MET), Some(NOT_MET)]);

    assert_eq!(f.settle(id), addr("team"));
    f.env.advance_block();
    assert_eq!(f.native(&addr("team")) - before, GRANT);
}

// Where the panel says it was not met, the funder gets the grant back.
#[test]
fn a_milestone_the_panel_says_was_not_met_returns_the_grant() {
    let f = Fixture::new();
    let survey = f.survey();
    let id = f.grant(survey, MET);
    let (funder, team) = (f.native(&addr("funder")), f.native(&addr("team")));
    f.answer(survey, [Some(NOT_MET), Some(NOT_MET), Some(MET)]);

    assert_eq!(f.settle(id), addr("funder"));
    f.env.advance_block();
    assert_eq!(f.native(&addr("funder")) - funder, GRANT);
    assert_eq!(f.native(&addr("team")), team);
}

// No verdict is not a yes: a survey nobody answered returns the grant.
#[test]
fn no_verdict_returns_the_grant() {
    let f = Fixture::new();
    let survey = f.survey();
    let id = f.grant(survey, MET);
    f.answer(survey, [None, None, None]);
    assert_eq!(f.settle(id), addr("funder"));
}

// A grant settles once its survey has closed, and only once.
#[test]
fn a_grant_settles_once_after_its_survey_closes() {
    let f = Fixture::new();
    let survey = f.survey();
    let id = f.grant(survey, MET);
    f.refused("anyone", HunchError::NotClosed, |c| {
        c.try_settle(id).unwrap_err()
    });

    let team = f.native(&addr("team"));
    f.answer(survey, [Some(MET), Some(MET), Some(MET)]);
    let mut first = f.pending("anyone", move |c| {
        c.settle(id);
    });
    let mut second = f.pending("someone-else", move |c| {
        c.settle(id);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!matches!(
        second.try_commit_transaction(),
        TryCommitResult::Ok
    ));
    drop((first, second));
    f.env.advance_block();
    assert_eq!(f.native(&addr("team")) - team, GRANT);
    f.refused("anyone", MilestoneError::AlreadySettled, |c| {
        c.try_settle(id).unwrap_err()
    });
}

// A grant must hold something, but not so much that its fees overflow; name one of the survey's
// options; and be made on a survey that exists, before it closes.
#[test]
fn grants_are_checked() {
    let f = Fixture::new();
    let survey = f.survey();
    let team = addr("team");
    f.refused("funder", MilestoneError::InvalidGrant, |c| {
        c.try_create(team, survey, MET, 0).unwrap_err()
    });
    f.refused("funder", MilestoneError::InvalidGrant, |c| {
        c.try_create(team, survey, 2, GRANT).unwrap_err()
    });
    f.refused("funder", MilestoneError::InvalidGrant, |c| {
        c.try_create(team, survey, MET, i128::MAX).unwrap_err()
    });
    f.refused("funder", HunchError::NoSuchSurvey, |c| {
        c.try_create(team, survey + 1, MET, GRANT).unwrap_err()
    });
    f.at(CLOSES_AT);
    f.refused("funder", MilestoneError::TooLate, |c| {
        c.try_create(team, survey, MET, GRANT).unwrap_err()
    });
}

// The funder pays the grant, and for what it stores, at the Hunch contract's prices: the grant
// and its settled flag. The contract's own balance never falls below where it started.
#[test]
fn the_funder_pays_for_what_the_grant_stores() {
    let f = Fixture::new();
    assert!(f.prices.item > 0);
    let survey = f.survey();
    let (funder, contract) = (f.native(&addr("funder")), f.native(&f.milestone));
    let id = f.grant(survey, MET);
    let fees = f.prices.item_cost(GRANT_BYTES) + f.prices.item_cost(hunch::FLAG_BYTES);
    assert_eq!(funder - f.native(&addr("funder")), GRANT + fees);
    f.answer(survey, [Some(MET), Some(MET), Some(MET)]);
    f.settle(id);
    f.env.advance_block();
    assert!(f.native(&f.milestone) >= contract);

    let largest = Grant {
        funder: addr("funder"),
        recipient: addr("team"),
        amount: i128::MAX,
        survey: u64::MAX,
        met: u32::MAX,
    };
    assert_eq!(encode_xdr(&largest).unwrap().len(), GRANT_BYTES as usize);
}
