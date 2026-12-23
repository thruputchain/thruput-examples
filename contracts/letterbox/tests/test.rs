//! The letterbox on the native executor: deposits, letters, keys, and what lands in one block.

mod common;

use common::*;
use erc20::{ERC20Client, ERC20MetadataClient};
use letterbox::command::{Command, Email, Transfer};
use letterbox::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

const POSTAGE: i128 = 1;

const DAY: u64 = 24 * 60 * 60;

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn email(text: &str) -> Email {
    text.try_into().unwrap()
}

// The address the withdrawal fixture pays: 32 bytes of 0x11.
fn wallet() -> ContractAddress {
    ContractAddress::from([0x11; 32])
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    codes: [MockContract; 2],
    letterbox: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, people)
    }

    // A letterbox with the keys of example.com and example.org active, `people` holding currency
    // and allowances, and the block a minute after the fixtures were signed.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let registrar = addr("registrar");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);
        let start = SIGNED_AT - 3 * DAY;

        env.advance_block_at(at(start - 1));
        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&founder, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&currency).mint(holder, 1_000_000);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            currency: Address::new(currency),
            registrar,
            inbox: email(INBOX),
            key_delay: TimeSpan::from_days(2),
            max_age: TimeSpan::from_days(1),
            postage: POSTAGE,
            item_fee,
        };

        // Deploy and start the letterbox in one transaction, so nobody can start it first.
        env.advance_block_at(at(start));
        let mut letterbox = founder;
        let started = terms.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                letterbox = deploy_contract(&sha256_static!("letterbox"), code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&letterbox, NATIVE / 100);
                }
                LetterboxClient::new(&letterbox).initialize(started.clone());
            }))
        })
        .assert_success();
        env.advance_block();

        env.transact(|tx| {
            tx.call(&registrar).run(move || {
                for domain in ["example.com", "example.org"] {
                    let key = test_key(domain);
                    LetterboxClient::new(&letterbox).propose_key(
                        domain.try_into().unwrap(),
                        key.selector.as_str().try_into().unwrap(),
                        BytesM(key.n),
                    );
                }
            })
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let (who, letterbox) = (*who, letterbox);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&letterbox, 1_000_000);
                    if item_fee > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&letterbox, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }

        env.advance_block_at(at(SIGNED_AT + 60));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        Self {
            env,
            codes: [code, token_code],
            letterbox,
            currency,
            terms,
        }
    }

    // Run `f` against the letterbox as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(LetterboxClient) -> R,
    ) -> TransactResult {
        let letterbox = self.letterbox;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(LetterboxClient::new(&letterbox))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(LetterboxClient) + 'static,
    ) -> MockTransactionHandler {
        let letterbox = self.letterbox;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || {
                f(LetterboxClient::new(&letterbox))
            }))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(
        &self,
        caller: &str,
        error: LetterboxError,
        f: impl FnOnce(LetterboxClient) -> CallError,
    ) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<LetterboxError>(), Some(error));
        });
    }

    fn deposit(&self, who: &str, to: &str, amount: i128) {
        let to = email(to);
        self.call(who, move |c| c.deposit(to, amount));
        self.env.advance_block();
    }

    fn deliver(&self, relayer: &str, letter: Vec<u8>) -> Delivery {
        let delivery = self
            .call(relayer, move |c| c.deliver(BytesM(letter)))
            .assert_return_as::<Delivery>();
        self.env.advance_block();
        delivery
    }

    fn deliver_refused(&self, letter: Vec<u8>, error: LetterboxError) {
        self.refused("relayer", error, move |c| {
            c.try_deliver(BytesM(letter)).unwrap_err()
        });
    }

    fn propose(&self, who: &str, domain: &str, selector: &str, modulus: Vec<u8>) -> TransactResult {
        let (domain, selector) = (domain.to_string(), selector.to_string());
        let result = self.call(who, move |c| {
            c.propose_key(
                domain.as_str().try_into().unwrap(),
                selector.as_str().try_into().unwrap(),
                BytesM(modulus),
            )
        });
        self.env.advance_block();
        result
    }

    fn balance(&self, of: &str) -> i128 {
        let of = email(of);
        self.call("viewer", move |c| c.balance(of))
            .assert_return_as::<i128>()
    }

    fn tokens(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    fn currency_of(&self, holder: &ContractAddress) -> i128 {
        self.tokens(&self.currency, holder)
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.tokens(&ADDRESS_NATIVE_TOKEN, holder)
    }

    // Move the block's time to `secs`.
    fn time(&self, secs: u64) {
        self.env.advance_block_at(at(secs));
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

/////////////////////// Mailboxes /////////////////////////////////////////////////////////////////

// Anyone deposits to an address. Its mailbox is the lowercase address's, however it was written.
#[test]
fn a_deposit_waits_in_the_mailbox_of_an_address() {
    let f = Fixture::new(&["sender"]);
    f.deposit("sender", "Alice@Example.COM", 100);
    assert_eq!(f.balance("alice@example.com"), 100);
    assert_eq!(f.currency_of(&f.letterbox), 100);
    f.refused("sender", LetterboxError::InvalidAddress, |c| {
        c.try_deposit(email("alice@localhost"), 1).unwrap_err()
    });
    f.refused("sender", LetterboxError::InvalidAmount, |c| {
        c.try_deposit(email("alice@example.com"), 0).unwrap_err()
    });
}

// Thirty people deposit to one address in one block. Each adds to its mailbox, and additions
// merge: all thirty land.
#[test]
fn a_crowd_deposits_to_one_address_in_one_block() {
    let crowd: Vec<String> = (0..30).map(|i| format!("friend-{i}")).collect();
    let people: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&people);
    let mut txs: Vec<_> = crowd
        .iter()
        .enumerate()
        .map(|(n, who)| {
            f.pending(who, move |c| {
                c.deposit(email("alice@example.com"), n as i128 + 1)
            })
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();
    assert_eq!(f.balance("alice@example.com"), (1..=30).sum::<i128>());
}

/////////////////////// Letters ///////////////////////////////////////////////////////////////////

// Alice's letter, signed by example.com with dkimpy, sends Bob 25. Whoever delivers it is paid the
// postage from Alice's mailbox.
#[test]
fn alice_sends_by_email() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 100);
    let delivery = f.deliver("relayer", letter("send"));
    assert_eq!(delivery.from, email("alice@example.com"));
    assert_eq!(
        delivery.command,
        Command::Send(Transfer {
            amount: 25,
            to: email("bob@example.org"),
        })
    );
    assert_eq!(f.balance("alice@example.com"), 100 - 25 - POSTAGE);
    assert_eq!(f.balance("bob@example.org"), 25);
    assert_eq!(f.currency_of(&addr("relayer")), 1_000_000 + POSTAGE);
    let id = delivery.letter;
    let when = f
        .call("viewer", move |c| c.delivered(id))
        .assert_return_as::<Option<TimePoint>>();
    assert!(when.is_some());
}

// Alice withdraws to an address on the chain, written in base58 in her subject.
#[test]
fn alice_withdraws_by_email() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 10);
    f.deliver("relayer", letter("withdraw"));
    assert_eq!(f.currency_of(&wallet()), 7);
    assert_eq!(f.balance("alice@example.com"), 10 - 7 - POSTAGE);
    assert_eq!(f.currency_of(&f.letterbox), 10 - 7 - POSTAGE);
}

// A letter with folds, odd spacing and capitals, as a client may write it, reads as it was meant.
// So does a letter signed with example.org's 1024-bit key.
#[test]
fn letters_read_as_their_senders_meant() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 10);
    f.deposit("sender", "dave@example.org", 10);
    f.deliver("relayer", letter("folded"));
    f.deliver("relayer", letter("small-key"));
    assert_eq!(f.balance("carol@example.net"), 3);
    assert_eq!(f.balance("alice@example.com"), 10 - 3 - POSTAGE + 1);
    assert_eq!(f.balance("dave@example.org"), 10 - 1 - POSTAGE);
}

// A letter changed after it was signed delivers nothing: here the amount, by a relayer who would
// rather Bob got more.
#[test]
fn a_changed_letter_delivers_nothing() {
    let f = Fixture::new(&["sender"]);
    f.deposit("sender", "alice@example.com", 100);
    let changed = String::from_utf8(letter("send"))
        .unwrap()
        .replace("send 25 to", "send 95 to");
    f.deliver_refused(changed.into_bytes(), LetterboxError::BadSignature);
    assert_eq!(f.balance("alice@example.com"), 100);
}

// A letter delivers once. Delivered again in a later block, it is refused; delivered twice in one
// block, the second conflicts on the first's mark and is left out.
#[test]
fn a_letter_delivers_once() {
    let f = Fixture::new(&["sender", "relayer", "copycat"]);
    f.deposit("sender", "alice@example.com", 100);
    let mut first = f.pending("relayer", |c| {
        c.deliver(BytesM(letter("send")));
    });
    let mut second = f.pending("copycat", |c| {
        c.deliver(BytesM(letter("send")));
    });
    assert_eq!(first.try_commit_transaction(), TryCommitResult::Ok);
    assert!(
        conflicts(second.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied)
    );
    drop((first, second));
    f.env.advance_block();
    f.deliver_refused(letter("send"), LetterboxError::AlreadyDelivered);
    assert_eq!(f.balance("bob@example.org"), 25);
    assert_eq!(f.currency_of(&addr("copycat")), 1_000_000);
}

// A provider may sign one message twice, with two keys, as it moves from one to the next. A
// letter's id is its sender and its Message-ID, so the second signature delivers nothing.
#[test]
fn a_second_signature_on_one_message_delivers_nothing() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 100);
    let mut next = test_key("example.org");
    next.selector = "next".into();
    f.propose("registrar", "example.com", "next", next.n.clone());
    f.time(SIGNED_AT + 3 * DAY);
    let draft = Draft::new("alice@example.com", "send 5 to bob@example.org", "rotating")
        .at(SIGNED_AT + 3 * DAY);
    f.deliver("relayer", draft.sign(&test_key("example.com")));
    f.deliver_refused(
        draft.sign_as(&next, "example.com"),
        LetterboxError::AlreadyDelivered,
    );
    assert_eq!(f.balance("bob@example.org"), 5);
}

// Only a domain's own key signs for its addresses, and for one at a time: example.org cannot sign
// for alice@example.com, nor for a subdomain's address. A key nobody proposed signs for nothing.
#[test]
fn only_an_addresss_own_domain_signs_for_it() {
    let f = Fixture::new(&["sender"]);
    f.deposit("sender", "alice@example.com", 100);
    let draft = Draft::new(
        "Alice <alice@example.com>",
        "send 50 to mallory@example.org",
        "m1",
    );
    f.deliver_refused(
        draft.sign(&test_key("example.org")),
        LetterboxError::Misaligned,
    );
    let sub = draft.clone().set("From", "alice@mail.example.com");
    f.deliver_refused(
        sub.sign(&test_key("example.com")),
        LetterboxError::Misaligned,
    );
    f.deliver_refused(
        draft.sign_as(&test_key("example.org"), "example.com"),
        LetterboxError::UnknownKey,
    );
    // A mailbox list, which a provider that checks only its first address might sign for Mallory.
    let list = draft
        .clone()
        .set("From", "Mallory <mallory@example.com>, <alice@example.com>");
    f.deliver_refused(
        list.sign(&test_key("example.com")),
        LetterboxError::InvalidAddress,
    );
    assert_eq!(f.balance("alice@example.com"), 100);
}

// A letter is to the inbox, and its subject is exactly a command. A reply to a letter that
// quotes a command, an automatic reply, and a letter to another inbox carry nothing out.
#[test]
fn only_a_command_to_the_inbox_is_carried_out() {
    let f = Fixture::new(&["sender"]);
    f.deposit("sender", "alice@example.com", 100);
    let key = test_key("example.com");
    let draft = Draft::new("alice@example.com", "send 50 to mallory@example.org", "r1");
    let reply = draft
        .clone()
        .set("Subject", "Re: send 50 to mallory@example.org");
    f.deliver_refused(reply.sign(&key), LetterboxError::BadCommand);
    let away = draft
        .clone()
        .set("Subject", "Automatic reply: send 50 to mallory@example.org");
    f.deliver_refused(away.sign(&key), LetterboxError::BadCommand);
    let elsewhere = draft.set("To", "letters@another-letterbox.example");
    f.deliver_refused(elsewhere.sign(&key), LetterboxError::WrongInbox);
    assert_eq!(f.balance("alice@example.com"), 100);
}

// A letter delivers for a day after it was signed, from up to fifteen minutes before the block's
// time, and not after its own `x=`.
#[test]
fn a_letter_keeps_for_a_day() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 100);
    let key = test_key("example.com");
    let now = SIGNED_AT + 2 * 60 * 60;
    f.time(now);
    let draft = |id: &str| Draft::new("alice@example.com", "send 1 to bob@example.org", id);
    let skew = CLOCK_SKEW.as_secs();
    f.deliver_refused(
        draft("early").at(now + skew + 60).sign(&key),
        LetterboxError::FromTheFuture,
    );
    f.deliver("relayer", draft("skewed").at(now + skew - 60).sign(&key));
    let expiring = Draft {
        extra: format!(" x={};", now - 1),
        ..draft("expiring")
    };
    f.deliver_refused(expiring.sign(&key), LetterboxError::Expired);

    let old = draft("old");
    f.time(SIGNED_AT + DAY);
    f.deliver("relayer", old.sign(&key));
    f.time(SIGNED_AT + DAY + 2);
    f.deliver_refused(draft("older").sign(&key), LetterboxError::Stale);
    assert_eq!(f.balance("bob@example.org"), 2);
}

/////////////////////// Several letters in one block ////////////////////////////////////////////

// Three letters of 30 and postage fit Alice's 100 and share a block. The runtime leaves out a
// fourth, which would take her below zero.
#[test]
fn letters_from_one_mailbox_share_a_block_while_it_holds_enough() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 100);
    let key = test_key("example.com");
    let letters: Vec<Vec<u8>> = (0..4)
        .map(|i| {
            Draft::new(
                "alice@example.com",
                "send 30 to bob@example.org",
                &format!("many-{i}"),
            )
            .sign(&key)
        })
        .collect();
    let mut txs: Vec<_> = letters
        .into_iter()
        .map(|letter| {
            f.pending("relayer", move |c| {
                c.deliver(BytesM(letter));
            })
        })
        .collect();
    for tx in &mut txs[..3] {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    // The fourth found 100 as the block began, as the others did, but the block's debits would
    // take the mailbox below zero.
    let fourth = txs[3].try_commit_transaction();
    assert_eq!(conflicts(fourth), vec![DbConflictCode::BoundsExceeded]);
    drop(txs);
    f.env.advance_block();
    assert_eq!(f.balance("alice@example.com"), 100 - 3 * 31);
    assert_eq!(f.balance("bob@example.org"), 90);
}

// Letters from many senders to one payee, and deposits to that payee, all land in one block: each
// adds to the payee's mailbox, and additions merge.
#[test]
fn letters_from_many_senders_share_a_block() {
    let f = Fixture::new(&["sender", "relayer", "friend"]);
    let key = test_key("example.com");
    let senders: Vec<String> = (0..10).map(|i| format!("user{i}@example.com")).collect();
    for sender in &senders {
        f.deposit("sender", sender, 10);
    }
    let mut txs: Vec<_> = senders
        .iter()
        .map(|sender| {
            let letter = Draft::new(sender, "send 5 to bob@example.org", sender).sign(&key);
            f.pending("relayer", move |c| {
                c.deliver(BytesM(letter));
            })
        })
        .collect();
    txs.push(f.pending("friend", |c| c.deposit(email("bob@example.org"), 50)));
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();
    assert_eq!(f.balance("bob@example.org"), 10 * 5 + 50);
    assert_eq!(f.currency_of(&addr("relayer")), 1_000_000 + 10 * POSTAGE);
}

// A letter that asks for more than the mailbox holds, with its postage, is refused, and its
// relayer paid nothing.
#[test]
fn a_letter_that_would_overdraw_is_refused() {
    let f = Fixture::new(&["sender"]);
    f.deposit("sender", "alice@example.com", 25);
    f.deliver_refused(letter("send"), LetterboxError::Overdrawn);
    f.deposit("sender", "alice@example.com", 1);
    f.deliver("relayer", letter("send"));
    assert_eq!(f.balance("alice@example.com"), 0);
}

/////////////////////// Keys ////////////////////////////////////////////////////////////////////

// A false key for example.com waits two days, in which Alice moves her money out with her real key.
// Once it is active, the forged letter finds her mailbox empty.
#[test]
fn a_false_key_gives_mailboxes_time_to_leave() {
    let f = Fixture::new(&["sender", "relayer"]);
    f.deposit("sender", "alice@example.com", 100);
    let mut mallory = test_key("example.org");
    mallory.selector = "mallory".into();
    let proposed = f.propose("registrar", "example.com", "mallory", mallory.n.clone());
    proposed.assert_event::<KeyProposed>(0, |_| {});

    let forged = |at: u64| {
        Draft::new(
            "alice@example.com",
            "send 99 to mallory@example.org",
            "forged",
        )
        .at(at)
        .sign_as(&mallory, "example.com")
    };
    f.deliver_refused(forged(SIGNED_AT), LetterboxError::KeyNotActive);

    let escape = Draft::new(
        "alice@example.com",
        &format!("withdraw 99 to {}", base58(&[0x22; 32])),
        "escape",
    );
    f.deliver("relayer", escape.sign(&test_key("example.com")));

    f.time(SIGNED_AT + 2 * DAY + 600);
    f.deliver_refused(forged(SIGNED_AT + 2 * DAY + 600), LetterboxError::Overdrawn);
    assert_eq!(f.currency_of(&ContractAddress::from([0x22; 32])), 99);
}

// A key the registrar revokes signs for nothing from that block on: for a key a domain retired, or
// whose private half it published.
#[test]
fn a_revoked_key_signs_nothing() {
    let f = Fixture::new(&["sender"]);
    f.deposit("sender", "alice@example.com", 100);
    let selector: Selector = test_key("example.com")
        .selector
        .as_str()
        .try_into()
        .unwrap();
    let revoked = selector.clone();
    f.call("registrar", move |c| {
        c.revoke_key("example.com".try_into().unwrap(), revoked)
    });
    f.env.advance_block();
    f.deliver_refused(letter("send"), LetterboxError::UnknownKey);
    let key = f
        .call("viewer", move |c| {
            c.key("example.com".try_into().unwrap(), selector)
        })
        .assert_return_as::<Option<Key>>();
    assert_eq!(key, None);
}

#[test]
fn only_the_registrar_proposes_sound_keys() {
    let f = Fixture::new(&[]);
    let n = test_key("example.com").n;
    let propose = |domain: &'static str, selector: &'static str, modulus: Vec<u8>| {
        move |c: LetterboxClient| {
            c.try_propose_key(
                domain.try_into().unwrap(),
                selector.try_into().unwrap(),
                BytesM(modulus),
            )
            .unwrap_err()
        }
    };
    f.refused(
        "mallory",
        LetterboxError::NotRegistrar,
        propose("example.com", "x", n.clone()),
    );
    let selector: Selector = test_key("example.com")
        .selector
        .as_str()
        .try_into()
        .unwrap();
    f.refused("mallory", LetterboxError::NotRegistrar, move |c| {
        c.try_revoke_key("example.com".try_into().unwrap(), selector)
            .unwrap_err()
    });
    f.refused(
        "registrar",
        LetterboxError::InvalidKey,
        propose("Example.com", "x", n.clone()),
    );
    f.refused(
        "registrar",
        LetterboxError::InvalidKey,
        propose("example.com", "X", n.clone()),
    );
    f.refused(
        "registrar",
        LetterboxError::InvalidKey,
        propose("localhost", "x", n.clone()),
    );
    f.refused(
        "registrar",
        LetterboxError::InvalidKey,
        propose("example.com", "a..b", n.clone()),
    );
    f.refused(
        "registrar",
        LetterboxError::InvalidKey,
        propose("example.com", "x", n[..64].to_vec()),
    );
    let mut even = n.clone();
    *even.last_mut().unwrap() &= 0xfe;
    f.refused(
        "registrar",
        LetterboxError::InvalidKey,
        propose("example.com", "x", even),
    );
}

#[test]
fn a_letterbox_starts_once_on_sound_terms() {
    let f = Fixture::new(&[]);
    let terms = f.terms.clone();
    f.refused("founder", LetterboxError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });
    let terms = &f.terms;
    let bad = [
        Terms {
            inbox: email("Letters@letterbox.example"),
            ..terms.clone()
        },
        Terms {
            inbox: email("letters"),
            ..terms.clone()
        },
        Terms {
            max_age: TimeSpan::ZERO,
            ..terms.clone()
        },
        Terms {
            postage: -1,
            ..terms.clone()
        },
        Terms {
            currency: Address::new(ADDRESS_NATIVE_TOKEN),
            ..terms.clone()
        },
        Terms {
            registrar: ContractAddress::default(),
            ..terms.clone()
        },
    ];
    for (i, terms) in bad.into_iter().enumerate() {
        let hash = f.codes[0].as_hash();
        let result = f.env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let fresh = deploy_contract(&SHA256Hash::from([i as u8; 32]), hash);
                let err = LetterboxClient::new(&fresh)
                    .try_initialize(terms.clone())
                    .unwrap_err();
                assert_eq!(
                    err.try_as::<LetterboxError>(),
                    Some(LetterboxError::InvalidTerms)
                );
            }))
        });
        result.assert_success();
    }
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

// Under priced storage, a deposit pays for its mailbox, and a letter for its mark and a `send`'s
// mailbox. The letterbox's native balance never falls below what it started with.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, &["sender", "relayer"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let letterbox = f.native(&f.letterbox);
    let before = |who: &str| f.native(&addr(who));
    let (sender, relayer) = (before("sender"), before("relayer"));

    f.deposit("sender", "alice@example.com", 100);
    f.deliver("relayer", letter("send"));
    f.deliver("relayer", letter("withdraw"));
    assert!(f.native(&f.letterbox) >= letterbox);
    assert_eq!(sender - f.native(&addr("sender")), fee);
    assert_eq!(relayer - f.native(&addr("relayer")), 3 * fee);
}

// The largest item a caller pays for fits the item fee.
#[test]
fn the_item_fee_covers_a_letters_mark() {
    let latest = encode_xdr(&TimePoint::MAX).unwrap();
    assert!(latest.len() <= MAX_ITEM_BYTES as usize);
}
