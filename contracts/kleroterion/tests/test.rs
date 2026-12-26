mod common;

use common::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use kleroterion::vrf::{self, BASEPOINT, IDENTITY};
use kleroterion::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const PRICE: i128 = 10_000;
const BOND: i128 = 1_000;
const STAKE: i128 = 100;
const FEE: i128 = 700;
const PANEL: u32 = 7;
const QUORUM: u32 = 4;
const PHASE: TimeSpan = TimeSpan::from_hours(1);

const START_BALANCE: i128 = 1_000_000;

// When storage is priced.
const NATIVE_BALANCE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn juror(i: usize) -> String {
    format!("juror-{i}")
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

/////////////////////// Ids and commitments, as a client computes them ///////////////////////////

fn deal_id_of(court: &ContractAddress, buyer: &str, salt: &SHA256Hash) -> DealId {
    tagged_hash(
        DEAL_DOMAIN,
        &[court.as_ref(), addr(buyer).as_ref(), &**salt],
    )
}

fn seed_commitment_of(court: &ContractAddress, deal: &DealId, party: Party) -> SHA256Hash {
    let byte = [party.byte()];
    tagged_hash(
        SEED_DOMAIN,
        &[court.as_ref(), &**deal, &byte, &*seed_salt(party)],
    )
}

fn ballot_commitment_of(
    court: &ContractAddress,
    deal: &DealId,
    round: u32,
    juror: &str,
    choice: Party,
) -> SHA256Hash {
    let key = Secret::new(juror).key;
    let byte = [choice.byte()];
    tagged_hash(
        BALLOT_DOMAIN,
        &[
            court.as_ref(),
            &**deal,
            &round.to_be_bytes(),
            &key,
            &byte,
            &*ballot_salt(juror, round),
        ],
    )
}

fn round_seed_of(court: &ContractAddress, deal: &DealId, round: u32) -> SHA256Hash {
    tagged_hash(
        BASE_DOMAIN,
        &[
            court.as_ref(),
            &**deal,
            &*seed_salt(Party::Buyer),
            &*seed_salt(Party::Seller),
            &round.to_be_bytes(),
        ],
    )
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every call that stores something paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 2],
    court: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
    // How many jurors joined when the court started: `juror-0` and on.
    jurors: usize,
}

impl Fixture {
    fn new(jurors: usize) -> Self {
        Self::with(Storage::Free, jurors, PANEL)
    }

    // A court started at `start()`, with `jurors` jurors in its pool. The buyer, the seller, every
    // juror, and Mallory and Victor hold the currency, and grant the court allowances on it and,
    // under priced storage, on the native token for the item fee.
    fn with(storage: Storage, jurors: usize, panel: u32) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let people: Vec<ContractAddress> = ["buyer", "seller", "mallory", "victor"]
            .into_iter()
            .map(String::from)
            .chain((0..jurors).map(juror))
            .map(|name| addr(&name))
            .collect();
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, i64::try_from(NATIVE_BALANCE).unwrap());
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the court starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE_BALANCE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&founder, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&currency).mint(holder, START_BALANCE);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            currency: Address::new(currency),
            bond: BOND,
            stake: STAKE,
            fee: FEE,
            panel,
            quorum: QUORUM,
            phase: PHASE,
            item_fee,
        };

        // Deploy and start the court in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut court = founder;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                court = deploy_contract(&sha256_static!("court"), code.as_hash());
                if storage == Storage::Priced {
                    // For the court's own items, with room to spare.
                    native.transfer(&court, NATIVE_BALANCE / 100);
                }
                KleroterionClient::new(&court).initialize(terms);
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let (who, court) = (*who, court);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&court, START_BALANCE);
                    if item_fee > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&court, NATIVE_BALANCE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        let f = Self {
            env,
            _codes: [code, token_code],
            court,
            currency,
            terms,
            jurors,
        };
        // Every juror joins in one block.
        for i in 0..jurors {
            f.call(&juror(i), Self::joining(&juror(i)));
        }
        f.next();
        f
    }

    fn next(&self) {
        self.env.advance_block();
    }

    // The block time now.
    fn now(&self) -> TimePoint {
        self.call("victor", |_| get_block_timepoint())
            .assert_return_as::<TimePoint>()
    }

    // Move to the first block `span` from now.
    fn skip(&self, span: TimeSpan) {
        let now = self.now();
        self.env.advance_block_at(now + span);
    }

    // Run `f` against the court as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(KleroterionClient) -> R,
    ) -> TransactResult {
        let court = self.court;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(KleroterionClient::new(&court))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(KleroterionClient) + 'static,
    ) -> MockTransactionHandler {
        let court = self.court;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(KleroterionClient::new(&court))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: KleroterionError,
        f: impl FnOnce(KleroterionClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<KleroterionError>(), Some(error));
        });
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("victor", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // How much currency `name` has gained since the start, or lost if negative.
    fn earned(&self, name: &str) -> i128 {
        self.balance(&self.currency, &addr(name)) - START_BALANCE
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }

    /////////////////////// Jurors ////////////////////////////////////////////////////////////

    // A join by `name`, with their key and a proof that they hold its secret.
    fn joining(name: &str) -> impl FnOnce(KleroterionClient) + use<> {
        let secret = Secret::new(name);
        let proof = secret.prove(&addr(name), &BASEPOINT);
        let key = secret.key;
        move |c| c.join(key, proof)
    }

    fn juror_of(&self, name: &str) -> Option<Juror> {
        let key = Secret::new(name).key;
        self.call("victor", move |c| c.juror(key))
            .assert_return_as::<Option<Juror>>()
    }

    fn bond(&self, name: &str) -> i128 {
        let key = Secret::new(name).key;
        self.call("victor", move |c| c.bond(key))
            .assert_return_as::<i128>()
    }

    // The seats the fixture's jurors hold.
    fn pool(&self) -> u64 {
        u64::try_from(self.jurors).unwrap()
    }

    fn seats(&self) -> u64 {
        self.call("victor", |c| c.seats()).assert_return_as::<u64>()
    }

    /////////////////////// Deals and disputes ///////////////////////////////////////////////

    // A deal from the buyer to the seller for `PRICE`, with `salt` making its id.
    fn open(&self, salt: &str) -> DealId {
        let (salt, court) = (salt_from(salt), self.court);
        let expected = deal_id_of(&court, "buyer", &salt);
        let agreement = salt_from("the agreement");
        let id = self
            .call("buyer", move |c| {
                c.open(addr("seller"), PRICE, agreement, salt)
            })
            .assert_return_as::<DealId>();
        assert_eq!(id, expected);
        self.next();
        id
    }

    fn deal(&self, id: DealId) -> Deal {
        self.call("victor", move |c| c.deal(id))
            .assert_return_as::<Option<Deal>>()
            .unwrap()
    }

    fn dispute_of(&self, id: DealId) -> Dispute {
        self.call("victor", move |c| c.dispute(id))
            .assert_return_as::<Option<Dispute>>()
            .unwrap()
    }

    // Dispute deal `id` as `party`, with a commitment checked against the court's own.
    fn dispute(&self, id: DealId, party: Party) {
        let court = self.court;
        let commitment = seed_commitment_of(&court, &id, party);
        self.call(party_name(party), move |c| {
            assert_eq!(
                seed_commitment(&court, &id, party, &seed_salt(party)),
                commitment
            );
            c.open_dispute(id, commitment)
        });
        self.next();
    }

    fn answer(&self, id: DealId, party: Party) {
        let commitment = seed_commitment_of(&self.court, &id, party);
        self.call(party_name(party), move |c| c.answer(id, commitment));
        self.next();
    }

    fn reveal_seed(&self, id: DealId, party: Party) {
        let salt = seed_salt(party);
        self.call(party_name(party), move |c| c.reveal_seed(id, salt));
        self.next();
    }

    fn draw(&self, id: DealId) -> u32 {
        let round = self
            .call("victor", move |c| c.draw(id))
            .assert_return_as::<u32>();
        self.next();
        round
    }

    // Open a deal, have the seller dispute it and the buyer answer, have both reveal their shares
    // of the seed, and draw the first round.
    fn disputed(&self, salt: &str) -> DealId {
        let id = self.open(salt);
        self.dispute(id, Party::Seller);
        self.answer(id, Party::Buyer);
        self.reveal_seed(id, Party::Buyer);
        self.reveal_seed(id, Party::Seller);
        assert_eq!(self.draw(id), 0);
        id
    }

    fn round(&self, id: DealId, round: u32) -> Round {
        self.call("victor", move |c| c.round(id, round))
            .assert_return_as::<Option<Round>>()
            .unwrap()
    }

    // The fixture's jurors a round drew: each of them finds out in private, from their secret.
    fn drawn(&self, id: DealId, round: u32) -> Vec<String> {
        let round = self.round(id, round);
        (0..self.jurors)
            .map(juror)
            .filter(|name| Secret::new(name).is_drawn(&round.base, round.threshold))
            .collect()
    }

    // A vote by `name` in deal `id`'s current round, for `choice`.
    fn voting(
        &self,
        id: DealId,
        name: &str,
        choice: Party,
    ) -> impl FnOnce(KleroterionClient) + use<> {
        let number = self.dispute_of(id).rounds - 1;
        let base = self.round(id, number).base;
        let secret = Secret::new(name);
        let proof = secret.prove(&addr(name), &base);
        let key = secret.key;
        let court = self.court;
        let commitment = ballot_commitment_of(&court, &id, number, name, choice);
        let salt = ballot_salt(name, number);
        move |c| {
            assert_eq!(
                ballot_commitment(&court, &id, number, &key, choice, &salt),
                commitment
            );
            c.vote(id, key, proof, commitment)
        }
    }

    // The reveal of `name`'s vote for `choice` in deal `id`'s current round.
    fn revealing(
        &self,
        id: DealId,
        name: &str,
        choice: Party,
    ) -> impl FnOnce(KleroterionClient) + use<> {
        let number = self.dispute_of(id).rounds - 1;
        let key = Secret::new(name).key;
        let salt = ballot_salt(name, number);
        move |c| c.reveal(id, key, choice, salt)
    }

    fn tally(&self, id: DealId, round: u32) -> Tally {
        self.call("victor", move |c| c.tally(id, round))
            .assert_return_as::<Tally>()
    }

    // Have each of `votes` vote in one block, then each of them reveal in one block, once voting
    // closes. Leaves the clock in the reveal phase.
    fn vote_and_reveal(&self, id: DealId, votes: &[(String, Party)]) {
        self.together(
            votes
                .iter()
                .map(|(name, choice)| (name.clone(), self.voting(id, name, *choice))),
        );
        self.skip(PHASE);
        self.together(
            votes
                .iter()
                .map(|(name, choice)| (name.clone(), self.revealing(id, name, *choice))),
        );
    }

    // Run each call in one block, and require every one to commit.
    fn together<F: FnOnce(KleroterionClient) + 'static>(
        &self,
        calls: impl IntoIterator<Item = (String, F)>,
    ) {
        let mut pending: Vec<_> = calls
            .into_iter()
            .map(|(caller, f)| self.pending(&caller, f))
            .collect();
        for tx in &mut pending {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(pending);
        self.next();
    }

    fn settle(&self, id: DealId) -> Verdict {
        let verdict = self
            .call("victor", move |c| c.settle(id))
            .assert_return_as::<Verdict>();
        self.next();
        verdict
    }

    fn collect(&self, id: DealId, name: &str) -> i128 {
        let key = Secret::new(name).key;
        let paid = self
            .call("victor", move |c| c.collect(id, key))
            .assert_return_as::<i128>();
        self.next();
        paid
    }

    // `voting`, for a vote expected to be refused.
    fn voting_refused(
        &self,
        id: DealId,
        name: &str,
    ) -> impl FnOnce(KleroterionClient) -> CallError + use<> {
        let number = self.dispute_of(id).rounds - 1;
        let base = self.round(id, number).base;
        let secret = Secret::new(name);
        let proof = secret.prove(&addr(name), &base);
        let key = secret.key;
        let commitment = ballot_commitment_of(&self.court, &id, number, name, Party::Buyer);
        move |c| c.try_vote(id, key, proof, commitment).unwrap_err()
    }

    // `revealing`, for a reveal expected to be refused.
    fn revealing_refused(
        &self,
        id: DealId,
        name: &str,
        choice: Party,
    ) -> impl FnOnce(KleroterionClient) -> CallError + use<> {
        let number = self.dispute_of(id).rounds - 1;
        let key = Secret::new(name).key;
        let salt = ballot_salt(name, number);
        move |c| c.try_reveal(id, key, choice, salt).unwrap_err()
    }

    fn joining_refused(name: &str) -> impl FnOnce(KleroterionClient) -> CallError + use<> {
        let secret = Secret::new(name);
        let proof = secret.prove(&addr(name), &BASEPOINT);
        let key = secret.key;
        move |c| c.try_join(key, proof).unwrap_err()
    }
}

// Each of `names`, voting for `choice`.
fn votes_for(names: &[String], choice: Party) -> Vec<(String, Party)> {
    names.iter().map(|name| (name.clone(), choice)).collect()
}

/////////////////////// Deals without a dispute //////////////////////////////////////////////////

#[test]
fn the_buyer_releases_and_the_seller_refunds() {
    let f = Fixture::new(0);
    let paid = f.open("paid");
    f.call("buyer", move |c| c.release(paid));
    let returned = f.open("returned");
    f.call("seller", move |c| c.refund(returned));
    f.next();

    assert_eq!(f.deal(paid).stage, Stage::Released);
    assert_eq!(f.deal(returned).stage, Stage::Refunded);
    assert_eq!(f.earned("seller"), PRICE);
    assert_eq!(f.earned("buyer"), -PRICE);

    // Only the buyer releases, only the seller refunds, and only an open deal.
    let open = f.open("open");
    f.refused("seller", KleroterionError::WrongParty, move |c| {
        c.try_release(open).unwrap_err()
    });
    f.refused("buyer", KleroterionError::WrongParty, move |c| {
        c.try_refund(open).unwrap_err()
    });
    f.refused("mallory", KleroterionError::NotAParty, move |c| {
        c.try_release(open).unwrap_err()
    });
    f.refused("buyer", KleroterionError::WrongStage, move |c| {
        c.try_release(paid).unwrap_err()
    });
}

#[test]
fn a_deal_needs_a_seller_an_amount_and_a_fresh_salt() {
    let f = Fixture::new(0);
    let (agreement, salt) = (salt_from("agreement"), salt_from("deal"));
    for seller in [addr("buyer"), ContractAddress::default(), f.court] {
        f.refused("buyer", KleroterionError::InvalidSeller, move |c| {
            c.try_open(seller, PRICE, agreement, salt).unwrap_err()
        });
    }
    f.refused("buyer", KleroterionError::InvalidAmount, move |c| {
        c.try_open(addr("seller"), 0, agreement, salt).unwrap_err()
    });
    f.open("deal");
    f.refused("buyer", KleroterionError::DealExists, move |c| {
        c.try_open(addr("seller"), PRICE, agreement, salt)
            .unwrap_err()
    });
}

// A release and a dispute in one block would each take the escrow: one lands.
#[test]
fn a_release_and_a_dispute_in_one_block_conflict() {
    let f = Fixture::new(0);
    let id = f.open("deal");
    let commitment = seed_commitment_of(&f.court, &id, Party::Seller);
    let mut release = f.pending("buyer", move |c| c.release(id));
    let mut dispute = f.pending("seller", move |c| c.open_dispute(id, commitment));
    assert_eq!(release.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(dispute.try_commit_transaction()).is_empty());
    drop((release, dispute));
    f.next();
    assert_eq!(f.deal(id).stage, Stage::Released);
    assert_eq!(f.earned("seller"), PRICE);
}

/////////////////////// The jury /////////////////////////////////////////////////////////////////

// The whole path: the seller disputes, the buyer answers, both reveal their shares of the seed,
// and a round is drawn. Each juror checks in private whether it drew them. The drawn vote in one
// block and reveal in one block; the majority decides, the winner gets the escrow and their fee,
// and the jurors who voted for the winner share the loser's fee.
#[test]
fn a_secret_jury_decides_a_dispute() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    let drawn = f.drawn(id, 0);
    assert!(drawn.len() >= 5, "{} drawn", drawn.len());

    // All but one vote for the seller.
    let (dissent, majority) = drawn.split_first().unwrap();
    let mut votes = votes_for(majority, Party::Seller);
    votes.push((dissent.clone(), Party::Buyer));
    f.vote_and_reveal(id, &votes);
    let tally = f.tally(id, 0);
    let ayes = u32::try_from(majority.len()).unwrap();
    assert_eq!(
        tally,
        Tally {
            cast: ayes + 1,
            buyer: 1,
            seller: ayes,
        }
    );

    // Settling waits for reveals to close.
    f.refused("victor", KleroterionError::TooEarly, move |c| {
        c.try_settle(id).unwrap_err()
    });
    f.skip(PHASE);
    let verdict = f.settle(id);
    let share = FEE / i128::from(ayes);
    assert_eq!(
        verdict,
        Verdict {
            winner: Some(Party::Seller),
            jury: Some(0),
            share,
        }
    );
    assert_eq!(f.deal(id).stage, Stage::Settled);

    // The seller gets the escrow, their fee back, and what does not divide.
    assert_eq!(f.earned("seller"), PRICE + FEE - share * i128::from(ayes));
    assert_eq!(f.earned("buyer"), -PRICE - FEE);
    for name in majority {
        assert_eq!(f.collect(id, name), share);
        assert_eq!(f.earned(name), share - BOND);
        assert_eq!(f.bond(name), BOND);
    }
    let key = Secret::new(dissent).key;
    f.refused("victor", KleroterionError::NotInMajority, move |c| {
        c.try_collect(id, key).unwrap_err()
    });
    // The dissenter got their stake back when they revealed, and nothing more.
    assert_eq!(f.bond(dissent), BOND);
    let first = Secret::new(&majority[0]).key;
    f.refused("victor", KleroterionError::AlreadyPaid, move |c| {
        c.try_collect(id, first).unwrap_err()
    });
    // Everything the court took in, it paid out, but the bonds.
    assert_eq!(
        f.balance(&f.currency, &f.court),
        i128::from(f.pool()) * BOND,
        "the court holds only the bonds"
    );
}

// Nobody can vote without the round drawing them, and the draw takes the juror's secret.
#[test]
fn only_the_drawn_can_vote() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    let drawn = f.drawn(id, 0);
    let undrawn = (0..f.jurors)
        .map(juror)
        .find(|name| !drawn.contains(name))
        .unwrap();

    // A juror the round did not draw has a true proof of an output that does not draw them.
    f.refused(
        &undrawn,
        KleroterionError::NotSelected,
        f.voting_refused(id, &undrawn),
    );

    // A drawn juror's proof is theirs: sent by anyone else, it is for another owner.
    let name = drawn[0].clone();
    let base = f.round(id, 0).base;
    let secret = Secret::new(&name);
    let proof = secret.prove(&addr(&name), &base);
    let key = secret.key;
    let commitment = salt_from("anything");
    f.refused("mallory", KleroterionError::NotYourKey, move |c| {
        c.try_vote(id, key, proof, commitment).unwrap_err()
    });
    // Nor can the owner of another key send it as their own.
    f.refused(&undrawn, KleroterionError::NotYourKey, move |c| {
        c.try_vote(id, key, proof, commitment).unwrap_err()
    });
    // And an undrawn juror cannot claim a drawn juror's output with their own key.
    let undrawn_key = Secret::new(&undrawn).key;
    f.refused(&undrawn, KleroterionError::BadProof, move |c| {
        c.try_vote(id, undrawn_key, proof, commitment).unwrap_err()
    });

    // The drawn juror votes, once.
    f.call(&name, f.voting(id, &name, Party::Buyer));
    f.next();
    f.refused(
        &name,
        KleroterionError::AlreadyVoted,
        f.voting_refused(id, &name),
    );
    // Voting closes a phase after the draw.
    f.skip(PHASE);
    f.refused(
        &drawn[1],
        KleroterionError::TooLate,
        f.voting_refused(id, &drawn[1]),
    );
}

// The party that reveals its share of the seed last knows the seed first: from the other's
// share and its own, it can work out the first round's base before anyone draws it. Here the
// seller does, tries keys until one is drawn, and has Mallory join with it before revealing. The
// pool was fixed when the dispute was answered, before either share was revealed, so her ballot
// is refused, and her seat does not change the round's threshold.
#[test]
fn the_pool_is_fixed_when_the_dispute_is_answered() {
    let f = Fixture::new(40);
    let id = f.open("deal");
    f.dispute(id, Party::Seller);
    f.answer(id, Party::Buyer);
    assert_eq!(f.dispute_of(id).answer.unwrap().seats, f.pool());
    f.reveal_seed(id, Party::Buyer);

    // The seller's work, off the chain.
    let seed = round_seed_of(&f.court, &id, 0);
    let (base, _) = hash_to_point_off_chain(&seed);
    let threshold = vrf::threshold(PANEL, f.pool() + 1);
    let ground = (0..)
        .map(|i| format!("mallory-{i}"))
        .find(|name| Secret::new(name).is_drawn(&base, threshold))
        .unwrap();
    let mallory = Secret::new(&ground);
    let join_proof = mallory.prove(&addr("mallory"), &BASEPOINT);
    let key = mallory.key;
    f.call("mallory", move |c| c.join(key, join_proof));
    f.next();
    assert_eq!(f.seats(), f.pool() + 1);

    f.reveal_seed(id, Party::Seller);
    f.draw(id);
    let round = f.round(id, 0);
    assert_eq!(round.base, base);
    assert_eq!(round.threshold, vrf::threshold(PANEL, f.pool()));
    assert!(mallory.is_drawn(&round.base, round.threshold));
    let proof = mallory.prove(&addr("mallory"), &round.base);
    let commitment = salt_from("mallory's vote");
    f.refused("mallory", KleroterionError::JoinedLate, move |c| {
        c.try_vote(id, key, proof, commitment).unwrap_err()
    });
}

// The buyer and the seller may be jurors, but not in their own dispute. Here the pool is smaller
// than the panel, so the round draws everyone, the buyer's key among them.
#[test]
fn a_party_cannot_judge_its_own_deal() {
    let f = Fixture::with(Storage::Free, 5, PANEL);
    f.call("buyer", Fixture::joining("buyer"));
    f.next();
    let id = f.disputed("deal");
    let round = f.round(id, 0);
    assert_eq!(round.threshold, u64::MAX);
    assert!(Secret::new("buyer").is_drawn(&round.base, round.threshold));
    f.refused(
        "buyer",
        KleroterionError::PartyCannotJudge,
        f.voting_refused(id, "buyer"),
    );
}

// Votes stay hidden until voting closes, and a reveal must open the ballot it claims. A ballot
// names its juror, so one copied from another juror cannot be opened when theirs is.
#[test]
fn a_vote_is_revealed_after_voting_closes() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    let drawn = f.drawn(id, 0);
    let (alice, bob, carol) = (drawn[0].clone(), drawn[1].clone(), drawn[2].clone());
    f.call(&alice, f.voting(id, &alice, Party::Seller));

    // Bob casts a copy of Alice's ballot, to vote as she does without making up his own mind.
    let alice_ballot = ballot_commitment_of(&f.court, &id, 0, &alice, Party::Seller);
    let base = f.round(id, 0).base;
    let bob_secret = Secret::new(&bob);
    let (bob_key, bob_proof) = (bob_secret.key, bob_secret.prove(&addr(&bob), &base));
    f.call(&bob, move |c| c.vote(id, bob_key, bob_proof, alice_ballot));
    f.next();

    // Nothing is revealed while voting is open, when it would show the vote to jurors yet to
    // cast theirs.
    f.refused(
        "victor",
        KleroterionError::TooEarly,
        f.revealing_refused(id, &alice, Party::Seller),
    );
    f.skip(PHASE);
    // A reveal must open the ballot, and there must be one.
    f.refused(
        "victor",
        KleroterionError::WrongVote,
        f.revealing_refused(id, &alice, Party::Buyer),
    );
    f.refused(
        "victor",
        KleroterionError::NoBallot,
        f.revealing_refused(id, &carol, Party::Seller),
    );
    f.call("victor", f.revealing(id, &alice, Party::Seller));
    f.next();
    f.refused(
        "victor",
        KleroterionError::AlreadyRevealed,
        f.revealing_refused(id, &alice, Party::Seller),
    );

    // Alice's salt and vote, now public, do not open Bob's copy: it is Alice's ballot, not his.
    let alice_salt = ballot_salt(&alice, 0);
    f.refused("victor", KleroterionError::WrongVote, move |c| {
        c.try_reveal(id, bob_key, Party::Seller, alice_salt)
            .unwrap_err()
    });
    f.skip(PHASE);
    f.refused(
        "victor",
        KleroterionError::TooLate,
        f.revealing_refused(id, &bob, Party::Seller),
    );
    // So Bob loses his stake.
    assert_eq!(f.bond(&bob), BOND - STAKE);
}

// A round short of its quorum is drawn again, with a new base, so a new jury. A juror who voted
// and did not reveal lost their stake, which goes to the jury that decides.
#[test]
fn a_round_short_of_its_quorum_is_drawn_again() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    let first = f.drawn(id, 0);
    assert!(first.len() >= 3);
    // Two reveal; a third votes and never reveals.
    f.call(&first[2], f.voting(id, &first[2], Party::Buyer));
    f.vote_and_reveal(id, &votes_for(&first[..2], Party::Buyer));
    f.skip(PHASE);
    assert_eq!(
        f.tally(id, 0),
        Tally {
            cast: 3,
            buyer: 2,
            seller: 0,
        }
    );
    assert_eq!(f.bond(&first[2]), BOND - STAKE);
    f.refused("victor", KleroterionError::Undecided, move |c| {
        c.try_settle(id).unwrap_err()
    });

    assert_eq!(f.draw(id), 1);
    assert_ne!(f.round(id, 1).base, f.round(id, 0).base);
    let second = f.drawn(id, 1);
    assert_ne!(second, first);
    assert!(second.len() >= usize::try_from(QUORUM).unwrap());
    let (dissent, majority) = second.split_first().unwrap();
    let mut votes = votes_for(majority, Party::Buyer);
    votes.push((dissent.clone(), Party::Seller));
    f.vote_and_reveal(id, &votes);
    f.skip(PHASE);

    // The lost stake joins the seller's fee in the jury's pool.
    let verdict = f.settle(id);
    let ayes = i128::try_from(majority.len()).unwrap();
    let pool = FEE + STAKE;
    assert_eq!(
        verdict,
        Verdict {
            winner: Some(Party::Buyer),
            jury: Some(1),
            share: pool / ayes,
        }
    );
    assert_eq!(f.collect(id, &majority[0]), pool / ayes);
    assert_eq!(f.earned("buyer"), pool - pool / ayes * ayes);
    // The first round's jurors are not paid for it.
    let first_only = first.iter().find(|name| !second.contains(name)).unwrap();
    let key = Secret::new(first_only).key;
    f.refused("victor", KleroterionError::NoBallot, move |c| {
        c.try_collect(id, key).unwrap_err()
    });
}

// A tied round is drawn again too. When the last round reaches no verdict, the escrow is split
// between the parties, and each gets its fee back.
#[test]
fn after_the_last_round_without_a_verdict_the_escrow_is_split() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    for round in 0..MAX_ROUNDS {
        if round > 0 {
            assert_eq!(f.draw(id), round);
        }
        let drawn = f.drawn(id, round);
        assert!(drawn.len() >= 4);
        // Two for each side: a tie.
        let mut votes = votes_for(&drawn[..2], Party::Buyer);
        votes.extend(votes_for(&drawn[2..4], Party::Seller));
        f.vote_and_reveal(id, &votes);
        f.skip(PHASE);
    }
    f.refused("victor", KleroterionError::NoRoundsLeft, move |c| {
        c.try_draw(id).unwrap_err()
    });
    let verdict = f.settle(id);
    assert_eq!(
        verdict,
        Verdict {
            winner: None,
            jury: None,
            share: 0,
        }
    );
    assert_eq!(f.earned("buyer"), -PRICE / 2);
    assert_eq!(f.earned("seller"), PRICE / 2);
}

/////////////////////// Defaults /////////////////////////////////////////////////////////////////

// A dispute nobody answers goes to the disputer, a phase after it opened.
#[test]
fn an_unanswered_dispute_goes_to_the_disputer() {
    let f = Fixture::new(0);
    let id = f.open("deal");
    f.dispute(id, Party::Buyer);
    f.refused("victor", KleroterionError::TooEarly, move |c| {
        c.try_settle(id).unwrap_err()
    });
    f.skip(PHASE);
    let commitment = seed_commitment_of(&f.court, &id, Party::Seller);
    f.refused("seller", KleroterionError::TooLate, move |c| {
        c.try_answer(id, commitment).unwrap_err()
    });
    let verdict = f.settle(id);
    assert_eq!(verdict.winner, Some(Party::Buyer));
    assert_eq!(verdict.jury, None);
    assert_eq!(f.earned("buyer"), 0);
    assert_eq!(f.earned("seller"), 0);
}

// Only the other party answers, and once.
#[test]
fn only_the_other_party_answers() {
    let f = Fixture::new(0);
    let id = f.open("deal");
    f.dispute(id, Party::Buyer);
    let commitment = seed_commitment_of(&f.court, &id, Party::Buyer);
    f.refused("buyer", KleroterionError::WrongParty, move |c| {
        c.try_answer(id, commitment).unwrap_err()
    });
    f.refused("mallory", KleroterionError::NotAParty, move |c| {
        c.try_answer(id, commitment).unwrap_err()
    });
    f.answer(id, Party::Seller);
    let commitment = seed_commitment_of(&f.court, &id, Party::Seller);
    f.refused("seller", KleroterionError::AlreadyAnswered, move |c| {
        c.try_answer(id, commitment).unwrap_err()
    });
}

// A party that does not reveal its share of the seed loses, and pays both fees, to the party that
// did. Nobody can draw a jury without both shares.
#[test]
fn a_party_that_hides_its_share_loses() {
    let f = Fixture::new(10);
    let id = f.open("deal");
    f.dispute(id, Party::Seller);
    f.answer(id, Party::Buyer);
    f.reveal_seed(id, Party::Seller);
    f.refused("victor", KleroterionError::SeedHidden, move |c| {
        c.try_draw(id).unwrap_err()
    });
    f.refused("victor", KleroterionError::TooEarly, move |c| {
        c.try_settle(id).unwrap_err()
    });
    f.skip(PHASE);
    let salt = seed_salt(Party::Buyer);
    f.refused("buyer", KleroterionError::TooLate, move |c| {
        c.try_reveal_seed(id, salt).unwrap_err()
    });
    let verdict = f.settle(id);
    assert_eq!(verdict.winner, Some(Party::Seller));
    assert_eq!(f.earned("seller"), PRICE + FEE);
    assert_eq!(f.earned("buyer"), -PRICE - FEE);
}

// The seed always holds both parties' salts. A commitment names its party, so the answering
// party cannot copy the disputer's and then reveal whatever salt the disputer reveals: that would
// leave the seed, and the jury, to the disputer alone.
#[test]
fn a_copied_commitment_cannot_be_opened() {
    let f = Fixture::new(10);
    let id = f.open("deal");
    f.dispute(id, Party::Seller);
    let copied = seed_commitment_of(&f.court, &id, Party::Seller);
    f.call("buyer", move |c| c.answer(id, copied));
    f.next();
    f.reveal_seed(id, Party::Seller);
    let seller_salt = seed_salt(Party::Seller);
    f.refused("buyer", KleroterionError::WrongSalt, move |c| {
        c.try_reveal_seed(id, seller_salt).unwrap_err()
    });
    f.refused("seller", KleroterionError::SaltRevealed, move |c| {
        c.try_reveal_seed(id, seller_salt).unwrap_err()
    });
}

/////////////////////// Concurrency ///////////////////////////////////////////////////////////////

// Settling pays out once: of two settlements in one block, one lands.
#[test]
fn two_settlements_in_one_block_conflict() {
    let f = Fixture::new(0);
    let id = f.open("deal");
    f.dispute(id, Party::Buyer);
    f.skip(PHASE);
    let mut first = f.pending("victor", move |c| {
        c.settle(id);
    });
    let mut second = f.pending("mallory", move |c| {
        c.settle(id);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.next();
    assert_eq!(f.earned("buyer"), 0);
    assert_eq!(f.balance(&f.currency, &f.court), 0);
}

// A juror's ballot, its reveal, and a collection each happen once: twice in one block, one lands.
#[test]
fn a_juror_acts_once_in_a_block() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    let drawn = f.drawn(id, 0);
    let (name, others) = (
        drawn[0].clone(),
        &drawn[1..usize::try_from(QUORUM).unwrap()],
    );
    let mut first = f.pending(&name, f.voting(id, &name, Party::Seller));
    let mut second = f.pending(&name, f.voting(id, &name, Party::Seller));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.next();
    assert_eq!(f.tally(id, 0).cast, 1);
    assert_eq!(f.bond(&name), BOND - STAKE);
    // Enough others vote with them for a verdict.
    f.together(
        others
            .iter()
            .map(|other| (other.clone(), f.voting(id, other, Party::Seller))),
    );

    f.skip(PHASE);
    let mut first = f.pending("victor", f.revealing(id, &name, Party::Seller));
    let mut second = f.pending("mallory", f.revealing(id, &name, Party::Seller));
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.next();
    assert_eq!(f.tally(id, 0).seller, 1);
    assert_eq!(f.bond(&name), BOND);
    f.together(
        others
            .iter()
            .map(|other| (other.clone(), f.revealing(id, other, Party::Seller))),
    );

    f.skip(PHASE);
    let share = f.settle(id).share;
    let key = Secret::new(&name).key;
    let mut first = f.pending("victor", move |c| {
        c.collect(id, key);
    });
    let mut second = f.pending("mallory", move |c| {
        c.collect(id, key);
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(second.try_commit_transaction()).is_empty());
    drop((first, second));
    f.next();
    assert_eq!(f.earned(&name), share - BOND);
}

// Joining adds a seat, and additions merge: a hundred jurors join in one block, as the fixture
// has them, and each is in the pool from the next. (The jury tests have a whole jury vote in one
// block, and reveal in one block, the same way.)
#[test]
fn a_hundred_jurors_join_in_one_block() {
    let f = Fixture::new(100);
    assert_eq!(f.seats(), f.pool());
    assert_eq!(
        f.balance(&f.currency, &f.court),
        i128::from(f.pool()) * BOND
    );
    assert_eq!(f.bond(&juror(f.jurors - 1)), BOND);
}

/////////////////////// The pool //////////////////////////////////////////////////////////////////

// Joining takes the key's secret, a key nobody else has, and a key that is not the identity.
#[test]
fn joining_takes_the_keys_secret() {
    let f = Fixture::new(1);
    let alice = Secret::new("juror-0");
    // Mallory registers Alice's key, with Alice's proof: it was made for Alice's account.
    let proof = alice.prove(&addr("juror-0"), &BASEPOINT);
    let key = alice.key;
    f.refused("mallory", KleroterionError::BadProof, move |c| {
        c.try_join(key, proof).unwrap_err()
    });
    // A vote's proof does not join: its `gamma` is not the key.
    let round_proof = alice.prove(&addr("mallory"), &Secret::new("x").key);
    f.refused("mallory", KleroterionError::BadProof, move |c| {
        c.try_join(key, round_proof).unwrap_err()
    });
    f.refused(
        "juror-0",
        KleroterionError::AlreadyJoined,
        Fixture::joining_refused("juror-0"),
    );
    let proof = alice.prove(&addr("mallory"), &BASEPOINT);
    f.refused("mallory", KleroterionError::InvalidKey, move |c| {
        c.try_join(IDENTITY, proof).unwrap_err()
    });
    assert_eq!(f.seats(), 1);
}

// A juror who leaves stops voting at once, and withdraws their bond two phases later, when every
// reveal they could owe has closed.
#[test]
fn a_juror_leaves_and_withdraws_two_phases_later() {
    let f = Fixture::new(40);
    let id = f.disputed("deal");
    let name = f.drawn(id, 0)[0].clone();
    let key = Secret::new(&name).key;
    f.call(&name, f.voting(id, &name, Party::Buyer));
    f.call(&name, move |c| c.leave(key));
    f.next();
    assert_eq!(f.seats(), f.pool() - 1);
    assert!(f.juror_of(&name).unwrap().left_at.is_some());
    f.refused(&name, KleroterionError::AlreadyLeft, move |c| {
        c.try_leave(key).unwrap_err()
    });

    // They still reveal what they voted, which gives back their stake.
    f.skip(PHASE);
    f.call("victor", f.revealing(id, &name, Party::Buyer));
    f.refused(&name, KleroterionError::StillBonded, move |c| {
        c.try_withdraw(key).unwrap_err()
    });
    f.skip(PHASE);
    f.refused("mallory", KleroterionError::NotYourKey, move |c| {
        c.try_withdraw(key).unwrap_err()
    });
    let amount = f
        .call(&name, move |c| c.withdraw(key))
        .assert_return_as::<i128>();
    assert_eq!(amount, BOND);
    f.next();
    assert_eq!(f.earned(&name), 0);
    assert_eq!(f.juror_of(&name), None);

    // A juror who has not left cannot withdraw.
    let other = (0..f.jurors)
        .map(juror)
        .find(|other| *other != name)
        .unwrap();
    let other_key = Secret::new(&other).key;
    f.refused(&other, KleroterionError::NotLeft, move |c| {
        c.try_withdraw(other_key).unwrap_err()
    });
}

/////////////////////// Starting //////////////////////////////////////////////////////////////////

#[test]
fn a_court_starts_once_on_terms_it_can_run() {
    let f = Fixture::new(0);
    let terms = f.terms;
    f.refused("founder", KleroterionError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });

    let bad = [
        Terms {
            currency: Address::new(ADDRESS_NATIVE_TOKEN),
            ..terms
        },
        Terms {
            currency: Address::new(ContractAddress::default()),
            ..terms
        },
        Terms { bond: 0, ..terms },
        Terms {
            stake: BOND + 1,
            ..terms
        },
        Terms { stake: 0, ..terms },
        Terms { fee: 0, ..terms },
        Terms { quorum: 0, ..terms },
        Terms {
            quorum: PANEL + 1,
            ..terms
        },
        Terms {
            phase: TimeSpan::from_secs(0),
            ..terms
        },
        Terms {
            phase: MAX_PHASE + TimeSpan::from_secs(1),
            ..terms
        },
        Terms {
            item_fee: -1,
            ..terms
        },
        Terms {
            item_fee: i128::MAX,
            ..terms
        },
    ];
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    for (i, terms) in bad.into_iter().enumerate() {
        let result = env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let court = deploy_contract(
                    &SHA256Hash::new([u8::try_from(i).unwrap(); 32]),
                    code.as_hash(),
                );
                let refused = KleroterionClient::new(&court)
                    .try_initialize(terms)
                    .unwrap_err();
                assert_eq!(
                    refused.try_as::<KleroterionError>(),
                    Some(KleroterionError::InvalidTerms)
                );
            }))
        });
        result.assert_success();
    }
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let most = usize::try_from(MAX_ITEM_BYTES).unwrap();
    let deal = Deal {
        buyer: addr("buyer"),
        seller: addr("seller"),
        amount: i128::MAX,
        agreement: SHA256Hash::new([0xff; 32]),
        stage: Stage::Settled,
    };
    assert_eq!(encode_xdr(&deal).unwrap().len(), most);
    let dispute = Dispute {
        disputer: Party::Seller,
        opened_at: TimePoint::MAX,
        commitment: SHA256Hash::new([0xff; 32]),
        answer: Some(Answer {
            commitment: SHA256Hash::new([0xff; 32]),
            answered_at: TimePoint::MAX,
            seats: u64::MAX,
        }),
        rounds: MAX_ROUNDS,
    };
    assert!(encode_xdr(&dispute).unwrap().len() <= most);
    let ballot = Ballot {
        owner: addr("juror"),
        commitment: SHA256Hash::new([0xff; 32]),
        choice: Some(Party::Seller),
        paid: true,
    };
    assert!(encode_xdr(&ballot).unwrap().len() <= most);
    let round = Round {
        base: [0xff; 32],
        threshold: u64::MAX,
        drawn_at: TimePoint::MAX,
    };
    assert!(encode_xdr(&round).unwrap().len() <= most);
    let juror = Juror {
        owner: addr("juror"),
        joined_at: TimePoint::MAX,
        left_at: Some(TimePoint::MAX),
    };
    assert!(encode_xdr(&juror).unwrap().len() <= most);
    let verdict = Verdict {
        winner: Some(Party::Seller),
        jury: Some(MAX_ROUNDS),
        share: i128::MAX,
    };
    assert!(encode_xdr(&verdict).unwrap().len() <= most);
}

// With storage priced, every call that stores something pays for it. The court's native balance
// never falls below what it had once it started.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, 12, PANEL);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let court = f.native(&f.court);
    let before = |who: &str| f.native(&addr(who));
    let (buyer, seller, victor) = (before("buyer"), before("seller"), before("victor"));

    let id = f.disputed("deal");
    let drawn = f.drawn(id, 0);
    let quorum = usize::try_from(QUORUM).unwrap();
    let voters: Vec<String> = drawn.iter().take(quorum + 1).cloned().collect();
    assert_eq!(voters.len(), quorum + 1);
    let paid = before(&voters[0]);
    f.vote_and_reveal(id, &votes_for(&voters, Party::Seller));
    f.skip(PHASE);
    f.settle(id);
    f.collect(id, &voters[0]);
    assert!(f.native(&f.court) >= court);

    // The buyer pays for the deal and their share of the seed; the seller for the dispute and
    // theirs; the drawer for the round and its counts, and the settlement; each voter for their
    // ballot.
    assert_eq!(buyer - f.native(&addr("buyer")), 2 * fee);
    assert_eq!(seller - f.native(&addr("seller")), 2 * fee);
    assert_eq!(victor - f.native(&addr("victor")), (DRAW_ITEMS + 1) * fee);
    assert_eq!(paid - f.native(&addr(&voters[0])), fee);
}
