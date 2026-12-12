#[path = "../../relay/tests/common/mod.rs"]
mod common;

use common::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use ferry::*;
use ferry_relay::bitcoin::RawHeader;
use ferry_relay::{Config, RelayClient, RelayError, TxProof};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::xdr::BytesM;
use thruput_sdk::*;

// The chain's clock: well after the test chain's blocks.
const NOW: u32 = ORIGIN + 30_000_000;

// The native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

// The tokens each seller starts with, and what an offer sells.
const STOCK: i128 = 1_000_000;
const AMOUNT: i128 = 1_000;

// An offer's price, in satoshis: 0.01 bitcoin.
const PRICE: u64 = 1_000_000;

const DEPOSIT: i128 = 5_000;
const CONFIRMATIONS: u32 = 6;
const WINDOW: TimeSpan = TimeSpan::from_hours(3);

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn nonce(name: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(name.as_bytes()).into())
}

// A buyer's tag, computed here as a wallet off the chain would, from the layout `tag` documents.
// Every hold in these tests checks it against the contract's own.
fn tag_of(ferry: &ContractAddress, offer: &OfferId, buyer: &str) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(TAG_DOMAIN);
    hasher.update(ferry.as_ref());
    hasher.update(**offer);
    hasher.update(addr(buyer).as_ref());
    SHA256Hash::new(hasher.finalize().into())
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

// A payment, mined into a block the relay has: the transaction and its proof.
#[derive(Clone)]
struct Paid {
    tx: Vec<u8>,
    proof: TxProof,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _codes: [MockContract; 3],
    ferry: ContractAddress,
    relay: ContractAddress,
    token: ContractAddress,
    terms: Terms,
    // The last header of the Bitcoin chain the tests mine, which the relay has.
    tip: RefCell<RawHeader>,
}

impl Fixture {
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, people)
    }

    // A relay on a test chain, a token, and a ferry, with the chain's clock at `NOW`. Each of
    // `people` holds the token and native tokens, and grants the ferry and the relay allowances
    // on both.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        // Whoever submits the test chain's headers to the relay.
        let people: Vec<_> = people.iter().chain(&["relayer"]).map(|p| addr(p)).collect();
        for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
            env.setup_grant_storage_tokens(who, NATIVE as i64);
        }
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                let prices = env.get_current_cost_model().as_xdr();
                let base = prices.base_data_item_cost;
                let per_byte = prices.bytestring_cost_per_byte;
                ferry::item_fee_needed(base, per_byte)
                    .max(ferry_relay::item_fee_needed(base, per_byte))
            }
        };

        let code = register_mock_contract(&env);
        let relay_code = ferry_relay::register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let checkpoint = test_checkpoint(0);
        let tip = checkpoint.header;

        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(NOW.into()));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let (mut ferry, mut relay, mut token) = (founder, founder, founder);
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                token = deploy_contract(&sha256_static!("token"), token_code.as_hash());
                relay = deploy_contract(&sha256_static!("relay"), relay_code.as_hash());
                ferry = deploy_contract(&sha256_static!("ferry"), code.as_hash());
                if storage == Storage::Priced {
                    for contract in [&token, &relay, &ferry] {
                        native.transfer(contract, NATIVE / 100);
                    }
                }
                ERC20MetadataClient::new(&token).initialize(&founder, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&token).mint(holder, STOCK);
                }
                RelayClient::new(&relay).initialize(Config {
                    rules: regtest(),
                    checkpoint,
                    item_fee,
                });
                FerryClient::new(&ferry).initialize(Terms {
                    relay: Address::new(relay),
                    item_fee,
                });
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let who = *who;
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&token).adjust_allowance(&ferry, STOCK);
                    for spender in [&ferry, &relay] {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(spender, NATIVE / 4);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, relay_code, token_code],
            ferry,
            relay,
            token,
            terms: Terms {
                relay: Address::new(relay),
                item_fee,
            },
            tip: RefCell::new(tip),
        }
    }

    // Run `f` against the ferry as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(FerryClient) -> R) -> TransactResult {
        let ferry = self.ferry;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(FerryClient::new(&ferry))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(FerryClient) + 'static,
    ) -> MockTransactionHandler {
        let ferry = self.ferry;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(FerryClient::new(&ferry))))
            .assert_success();
        tx
    }

    // The error a call as `caller` throws.
    fn refused(&self, caller: &str, error: FerryError, f: impl FnOnce(FerryClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<FerryError>(), Some(error));
        });
    }

    // An offer of `AMOUNT` tokens from `seller`, for `PRICE` satoshis to their address.
    fn offer(&self, seller: &str) -> Offer {
        Offer {
            seller: addr(seller),
            token: Address::new(self.token),
            amount: AMOUNT,
            price: PRICE,
            script: BytesM(p2wpkh(seller)),
            confirmations: CONFIRMATIONS,
            deposit: DEPOSIT,
            window: WINDOW,
        }
    }

    fn list(&self, seller: &str, name: &str) -> OfferId {
        let (offer, nonce) = (self.offer(seller), nonce(name));
        let id = self
            .call(seller, move |c| c.list(nonce, offer))
            .assert_return_as::<OfferId>();
        self.env.advance_block();
        id
    }

    fn hold(&self, buyer: &str, id: OfferId) -> SHA256Hash {
        let tag = self
            .call(buyer, move |c| c.hold(id))
            .assert_return_as::<SHA256Hash>();
        assert_eq!(tag, tag_of(&self.ferry, &id, buyer));
        self.env.advance_block();
        tag
    }

    // Mine `tx` into a block, among other transactions, with blocks on top so that it is
    // `depth` deep, and submit them to the relay.
    fn mine(&self, tx: Vec<u8>, depth: u32) -> Paid {
        self.mine_all(vec![tx], depth).pop().unwrap()
    }

    fn mine_all(&self, txs: Vec<Vec<u8>>, depth: u32) -> Vec<Paid> {
        let mut txids: Vec<_> = (0..3u8).map(|i| sha256d(&[0xc0, i])).collect();
        let first = txids.len();
        txids.extend(txs.iter().map(|tx| sha256d(tx)));
        let (root, branches) = merkle_tree(&txids);
        let parent = *self.tip.borrow();
        let block = mine(&sha256d(&parent), &root, time_of(&parent) + 600, EASY);
        let on_top = extend(&block, depth as usize - 1, 600, &format!("{root:?}"));
        self.relay_headers(&[vec![block], on_top].concat());
        txs.into_iter()
            .enumerate()
            .map(|(i, tx)| Paid {
                tx,
                proof: TxProof {
                    block: sha256d(&block),
                    branch: VecM(branches[first + i].clone()),
                    index: (first + i) as u32,
                },
            })
            .collect()
    }

    // Submit `headers`, which build on the test chain's tip, to the relay.
    fn relay_headers(&self, headers: &[RawHeader]) {
        let relay = self.relay;
        let batch = VecM(headers.to_vec());
        self.env
            .transact(|tx| {
                tx.call(&addr("relayer"))
                    .run(move || RelayClient::new(&relay).submit(batch))
            })
            .assert_success();
        self.env.advance_block();
        *self.tip.borrow_mut() = *headers.last().unwrap();
    }

    // Mine `n` more blocks on the test chain.
    fn wait(&self, n: usize) {
        let more = extend(&self.tip.borrow(), n, 600, "wait");
        self.relay_headers(&more);
    }

    fn settle(&self, caller: &str, id: OfferId, buyer: &str, paid: &Paid) {
        let (buyer, tx, proof) = (addr(buyer), BytesM(paid.tx.clone()), paid.proof.clone());
        self.call(caller, move |c| c.settle(id, buyer, tx, proof));
        self.env.advance_block();
    }

    fn settle_refused(&self, id: OfferId, buyer: &str, paid: &Paid, error: FerryError) {
        let (buyer, tx, proof) = (addr(buyer), BytesM(paid.tx.clone()), paid.proof.clone());
        self.refused("anyone", error, move |c| {
            c.try_settle(id, buyer, tx, proof).unwrap_err()
        });
    }

    fn status(&self, id: OfferId) -> Status {
        self.call("viewer", move |c| c.status(id))
            .assert_return_as::<Status>()
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // How many tokens `holder` has, past the `STOCK` each started with.
    fn tokens(&self, holder: &str) -> i128 {
        self.balance(&self.token, &addr(holder)) - STOCK
    }

    fn native(&self, holder: &str) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, &addr(holder))
    }

    // Move the chain's clock past `WINDOW`.
    fn after_the_window(&self) {
        let now = self
            .call("viewer", |_| get_block_timepoint())
            .assert_return_as::<TimePoint>();
        self.env.advance_block_at(now + WINDOW);
    }
}

// A payment of `price` to `seller`'s address that carries `tags`.
fn payment(seller: &str, price: u64, tags: &[SHA256Hash]) -> Vec<u8> {
    let mut outputs = vec![(price, p2wpkh(seller)), (50_000, p2wpkh("change"))];
    outputs.extend(tags.iter().map(|tag| (0, op_return(&**tag))));
    transaction(2, &outputs)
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

/////////////////////// A sale ///////////////////////////////////////////////////////////////////

// Sam lists tokens for 0.01 bitcoin. Alice holds the offer, pays on Bitcoin with her tag, and
// once the payment is six blocks deep, settles: she has the tokens and her deposit back, and Sam
// has the bitcoin.
#[test]
fn a_buyer_pays_on_bitcoin_and_takes_the_tokens() {
    let f = Fixture::new(&["sam", "alice"]);
    let alice_native = f.native("alice");
    let id = f.list("sam", "first");
    assert_eq!(f.tokens("sam"), -AMOUNT);
    assert_eq!(f.balance(&f.token, &f.ferry), AMOUNT);

    let tag = f.hold("alice", id);
    assert_eq!(f.native("alice"), alice_native - DEPOSIT);
    assert!(matches!(f.status(id), Status::Held(hold) if hold.buyer == addr("alice")));

    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    f.settle("alice", id, "alice", &paid);

    assert_eq!(f.tokens("alice"), AMOUNT);
    assert_eq!(f.native("alice"), alice_native);
    let txid = sha256d(&paid.tx);
    assert_eq!(
        f.status(id),
        Status::Sold(Sale {
            buyer: addr("alice"),
            txid,
        })
    );
    let spent = f
        .call("viewer", move |c| c.spent(txid))
        .assert_return_as::<Option<OfferId>>();
    assert_eq!(spent, Some(id));
    f.settle_refused(id, "alice", &paid, FerryError::Closed);
}

#[test]
fn the_payment_must_be_as_deep_as_the_seller_asks() {
    let f = Fixture::new(&["sam", "alice"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS - 1);
    f.settle_refused(id, "alice", &paid, FerryError::TooShallow);
    f.wait(1);
    f.settle("alice", id, "alice", &paid);
}

#[test]
fn the_payment_must_pay_the_price_to_the_sellers_address() {
    let f = Fixture::new(&["sam", "alice"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let short = f.mine(payment("sam", PRICE - 1, &[tag]), CONFIRMATIONS);
    f.settle_refused(id, "alice", &short, FerryError::Underpaid);
    let elsewhere = f.mine(payment("someone", PRICE, &[tag]), CONFIRMATIONS);
    f.settle_refused(id, "alice", &elsewhere, FerryError::Underpaid);
    // Two outputs to the seller's address count together.
    let halves = transaction(
        1,
        &[
            (PRICE / 2, p2wpkh("sam")),
            (PRICE / 2, p2wpkh("sam")),
            (0, op_return(&*tag)),
        ],
    );
    let halves = f.mine(halves, CONFIRMATIONS);
    f.settle("alice", id, "alice", &halves);
}

// The tag names the offer and the buyer: a payment without it, or with another buyer's or for
// another offer, settles nothing.
#[test]
fn the_payment_must_carry_the_buyers_tag() {
    let f = Fixture::new(&["sam", "alice", "bob"]);
    let id = f.list("sam", "first");
    let other = f.list("sam", "second");
    let tag = f.hold("alice", id);
    for tags in [
        vec![],
        vec![tag_of(&f.ferry, &id, "bob")],
        vec![tag_of(&f.ferry, &other, "alice")],
    ] {
        let paid = f.mine(payment("sam", PRICE, &tags), CONFIRMATIONS);
        f.settle_refused(id, "alice", &paid, FerryError::Untagged);
    }
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    f.settle("alice", id, "alice", &paid);
}

// Anyone may show a payment, and the tokens go to the buyer its tag names. Mallory, who copies
// Alice's payment off Bitcoin, can only settle Alice's purchase for her, even once Alice's hold
// has run out.
#[test]
fn whoever_shows_a_payment_the_tokens_go_to_its_buyer() {
    let f = Fixture::new(&["sam", "alice", "mallory"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    f.settle_refused(id, "mallory", &paid, FerryError::StillHeld);
    f.after_the_window();
    f.settle_refused(id, "mallory", &paid, FerryError::Untagged);
    f.settle("mallory", id, "alice", &paid);
    assert_eq!(f.tokens("alice"), AMOUNT);
    assert_eq!(f.tokens("mallory"), 0);
}

// One payment that carries tags for two offers, and pays for one, settles one.
#[test]
fn a_payment_settles_one_offer() {
    let f = Fixture::new(&["sam", "alice"]);
    let first = f.list("sam", "first");
    let second = f.list("sam", "second");
    let tags = [f.hold("alice", first), f.hold("alice", second)];
    let paid = f.mine(payment("sam", PRICE, &tags), CONFIRMATIONS);
    f.settle("alice", first, "alice", &paid);
    f.settle_refused(second, "alice", &paid, FerryError::AlreadySpent);
}

#[test]
fn a_malformed_payment_is_refused() {
    let f = Fixture::new(&["sam", "alice"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let tx = payment("sam", PRICE, &[tag]);
    let mut witnessed = tx[..4].to_vec();
    witnessed.extend_from_slice(&[0x00, 0x01]);
    witnessed.extend_from_slice(&tx[4..]);
    let paid = f.mine(witnessed, CONFIRMATIONS);
    f.settle_refused(id, "alice", &paid, FerryError::MalformedPayment);
}

// A payment whose block a heavier branch replaced is in no block of the best chain.
#[test]
fn a_replaced_payment_settles_nothing() {
    let f = Fixture::new(&["sam", "alice"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let fork = *f.tip.borrow();
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    let heavier = extend(&fork, CONFIRMATIONS as usize + 1, 700, "heavier");
    f.relay_headers(&heavier);
    f.settle_refused(id, "alice", &paid, FerryError::TooShallow);
    let depth = {
        let (relay, proof) = (f.relay, paid.proof.clone());
        let txid = sha256d(&paid.tx);
        f.call("viewer", move |_| {
            RelayClient::new(&relay).verify_tx(txid, proof)
        })
        .assert_return_as::<u32>()
    };
    assert_eq!(depth, 0);
}

/////////////////////// Holds ///////////////////////////////////////////////////////////////////

#[test]
fn two_holds_on_one_offer_in_one_block_conflict() {
    let f = Fixture::new(&["sam", "alice", "bob"]);
    let id = f.list("sam", "first");
    let mut alice = f.pending("alice", move |c| {
        c.hold(id);
    });
    let mut bob = f.pending("bob", move |c| {
        c.hold(id);
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(bob.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((alice, bob));
    f.env.advance_block();
    assert!(matches!(f.status(id), Status::Held(hold) if hold.buyer == addr("alice")));
}

// A hold keeps others from the offer until it runs out. The next buyer to take the offer after
// that sends the deposit to the seller.
#[test]
fn a_hold_that_runs_out_forfeits_its_deposit() {
    let f = Fixture::new(&["sam", "alice", "bob"]);
    let (sam, alice) = (f.native("sam"), f.native("alice"));
    let id = f.list("sam", "first");
    f.hold("alice", id);
    f.refused("bob", FerryError::StillHeld, move |c| {
        c.try_hold(id).unwrap_err()
    });
    f.refused("alice", FerryError::StillHeld, move |c| {
        c.try_hold(id).unwrap_err()
    });
    f.after_the_window();
    f.hold("bob", id);
    assert_eq!(f.native("sam"), sam + DEPOSIT);
    assert_eq!(f.native("alice"), alice - DEPOSIT);
    assert!(matches!(f.status(id), Status::Held(hold) if hold.buyer == addr("bob")));
}

// A buyer whose payment was slow settles after the hold runs out, so long as nobody else took the
// offer, and has the deposit back.
#[test]
fn a_late_buyer_settles_while_nobody_else_takes_the_offer() {
    let f = Fixture::new(&["sam", "alice"]);
    let alice = f.native("alice");
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    f.after_the_window();
    f.settle("alice", id, "alice", &paid);
    assert_eq!(f.tokens("alice"), AMOUNT);
    assert_eq!(f.native("alice"), alice);
}

// A buyer who paid without holding the offer may settle once nobody's hold lasts: the hold's
// deposit goes to the seller.
#[test]
fn a_buyer_who_did_not_hold_settles_after_the_hold_runs_out() {
    let f = Fixture::new(&["sam", "alice", "bob"]);
    let sam = f.native("sam");
    let id = f.list("sam", "first");
    f.hold("alice", id);
    let paid = f.mine(
        payment("sam", PRICE, &[tag_of(&f.ferry, &id, "bob")]),
        CONFIRMATIONS,
    );
    f.settle_refused(id, "bob", &paid, FerryError::StillHeld);
    f.after_the_window();
    f.settle("bob", id, "bob", &paid);
    assert_eq!(f.tokens("bob"), AMOUNT);
    assert_eq!(f.native("sam"), sam + DEPOSIT);
}

/////////////////////// Offers ///////////////////////////////////////////////////////////////////

#[test]
fn the_seller_withdraws_an_offer_nobody_holds() {
    let f = Fixture::new(&["sam", "alice"]);
    let sam = f.native("sam");
    let id = f.list("sam", "first");
    f.refused("alice", FerryError::NotSeller, move |c| {
        c.try_withdraw(id).unwrap_err()
    });
    f.hold("alice", id);
    f.refused("sam", FerryError::StillHeld, move |c| {
        c.try_withdraw(id).unwrap_err()
    });
    f.after_the_window();
    f.call("sam", move |c| c.withdraw(id));
    f.env.advance_block();
    assert_eq!(f.status(id), Status::Withdrawn);
    assert_eq!(f.tokens("sam"), 0);
    assert_eq!(f.native("sam"), sam + DEPOSIT);
    f.refused("alice", FerryError::Closed, move |c| {
        c.try_hold(id).unwrap_err()
    });
}

#[test]
fn an_offer_must_be_sound() {
    let f = Fixture::new(&["sam", "alice"]);
    let offer = f.offer("sam");
    let refused = |who: &str, offer: Offer, error: FerryError| {
        let nonce = nonce("bad");
        f.refused(who, error, move |c| c.try_list(nonce, offer).unwrap_err());
    };
    refused("alice", offer.clone(), FerryError::NotSeller);
    let changes: [fn(&mut Offer); 9] = [
        |o| o.amount = 0,
        |o| o.price = 0,
        |o| o.price = MAX_PRICE + 1,
        |o| o.script = BytesM(vec![]),
        |o| o.confirmations = 0,
        |o| o.confirmations = MAX_CONFIRMATIONS + 1,
        |o| o.deposit = 0,
        |o| o.window = TimeSpan::from_secs(0),
        |o| o.window = MAX_WINDOW + TimeSpan::from_secs(1),
    ];
    for change in changes {
        let mut bad = offer.clone();
        change(&mut bad);
        refused("sam", bad, FerryError::InvalidOffer);
    }
    let id = f.list("sam", "first");
    let (again, first) = (offer.clone(), nonce("first"));
    f.refused("sam", FerryError::AlreadyListed, move |c| {
        c.try_list(first, again).unwrap_err()
    });
    let expected = {
        let mut hasher = Sha256::new();
        hasher.update(OFFER_DOMAIN);
        hasher.update(f.ferry.as_ref());
        hasher.update(addr("sam").as_ref());
        hasher.update(*nonce("first"));
        SHA256Hash::new(hasher.finalize().into())
    };
    assert_eq!(id, expected);
}

/////////////////////// Blocks of Thruput ////////////////////////////////////////////////////////

// Ten buyers' payments, in one Bitcoin block, settle ten offers in one block of Thruput, beside a
// relayer's batch of headers: each settlement writes only its own offer and payment, and reads the
// relay as the block began.
#[test]
fn settlements_of_many_offers_share_a_block() {
    let buyers: Vec<String> = (0..10).map(|i| format!("buyer-{i}")).collect();
    let people: Vec<&str> = ["sam"]
        .into_iter()
        .chain(buyers.iter().map(|b| b.as_str()))
        .collect();
    let f = Fixture::new(&people);
    let mut txs = vec![];
    let mut ids = vec![];
    for buyer in &buyers {
        let id = f.list("sam", buyer);
        txs.push(payment("sam", PRICE, &[f.hold(buyer, id)]));
        ids.push(id);
    }
    let paid = f.mine_all(txs, CONFIRMATIONS);

    let more = VecM(extend(&f.tip.borrow(), 3, 600, "more"));
    let relay = f.relay;
    let mut relayer = f.env.transaction().build();
    relayer
        .call(&addr("relayer"))
        .run(move || {
            RelayClient::new(&relay).submit(more);
        })
        .assert_success();
    let mut settlements: Vec<_> = buyers
        .iter()
        .zip(ids)
        .zip(paid)
        .map(|((buyer, id), paid)| {
            let (who, tx, proof) = (addr(buyer), BytesM(paid.tx), paid.proof);
            f.pending(buyer, move |c| c.settle(id, who, tx, proof))
        })
        .collect();
    assert_eq!(relayer.try_commit_transaction(), TryCommitResult::Ok);
    for settlement in &mut settlements {
        assert_eq!(settlement.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop((relayer, settlements));
    f.env.advance_block();
    for buyer in &buyers {
        assert_eq!(f.tokens(buyer), AMOUNT);
    }
}

// Two settlements with one payment in one block: one lands.
#[test]
fn two_settlements_of_one_offer_in_one_block_conflict() {
    let f = Fixture::new(&["sam", "alice", "bob"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    let settle = |who: &str| {
        let (tx, proof) = (BytesM(paid.tx.clone()), paid.proof.clone());
        f.pending(who, move |c| c.settle(id, addr("alice"), tx, proof))
    };
    let (mut alice, mut bob) = (settle("alice"), settle("bob"));
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(bob.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((alice, bob));
    f.env.advance_block();
    assert_eq!(f.tokens("alice"), AMOUNT);
}

/////////////////////// Storage //////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let offer = Offer {
        seller: addr("sam"),
        token: Address::new(addr("token")),
        amount: i128::MAX,
        price: MAX_PRICE,
        script: BytesM(vec![0xff; MAX_SCRIPT_BYTES as usize]),
        confirmations: MAX_CONFIRMATIONS,
        deposit: i128::MAX,
        window: MAX_WINDOW,
    };
    assert_eq!(encode_xdr(&offer).unwrap().len(), MAX_ITEM_BYTES as usize);
    let sold = Status::Sold(Sale {
        buyer: addr("alice"),
        txid: SHA256Hash::new([0xff; 32]),
    });
    assert!(encode_xdr(&sold).unwrap().len() <= MAX_ITEM_BYTES as usize);
    let held = Status::Held(Hold {
        buyer: addr("alice"),
        until: TimePoint::new(u64::MAX),
    });
    assert!(encode_xdr(&held).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, the seller pays for an offer and its status, and whoever settles for the
// record of the payment. The ferry's own native balance never falls below its deposits.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, &["sam", "alice", "carol"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let (sam, carol) = (f.native("sam"), f.native("carol"));
    let ferry = f.balance(&ADDRESS_NATIVE_TOKEN, &f.ferry);
    let id = f.list("sam", "first");
    assert_eq!(sam - f.native("sam"), 2 * fee);
    let tag = f.hold("alice", id);
    let paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    f.settle("carol", id, "alice", &paid);
    assert_eq!(carol - f.native("carol"), fee);
    assert!(f.balance(&ADDRESS_NATIVE_TOKEN, &f.ferry) >= ferry);
}

#[test]
fn relay_errors_reach_the_settler() {
    let f = Fixture::new(&["sam", "alice"]);
    let id = f.list("sam", "first");
    let tag = f.hold("alice", id);
    let mut paid = f.mine(payment("sam", PRICE, &[tag]), CONFIRMATIONS);
    paid.proof.index ^= 1;
    let (tx, proof) = (BytesM(paid.tx.clone()), paid.proof.clone());
    f.call("alice", move |c| {
        let refused = c.try_settle(id, addr("alice"), tx, proof).unwrap_err();
        assert_eq!(refused.try_as::<RelayError>(), Some(RelayError::BadProof));
    });
}
