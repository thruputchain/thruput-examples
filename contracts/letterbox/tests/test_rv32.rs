//! The letterbox compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in the
//! guest's memory and under its gas meter, so it measures what letters cost, up to the largest the
//! contract reads. Run it with `thruput test -p letterbox`, after building `letterbox` and `erc20`.

mod common;

use common::*;
use letterbox::dkim::{MAX_FIELDS, MAX_SIGNED, MAX_TAGS};
use letterbox::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// What a call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, Cost) {
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named(who)).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *Arc::clone(&out).lock().unwrap() = Some((value, used));
        })
    });
    result.assert_success();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    env.advance_block();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

struct Fixture {
    env: TestEnvironmentHandle,
    letterbox: ContractAddress,
}

impl Fixture {
    // A letterbox on the RV32 artifacts, with storage free and no key delay, holding the keys of
    // example.com and example.org, and a currency the sender holds.
    fn new() -> (Self, Cost) {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(SIGNED_AT + 60));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
        let code = env.setup_create_contract(&load_rv32_contract(artifact("letterbox.rv32a")));
        let sender = ContractAddress::named("sender");
        let (currency, _) = run(&env, "sender", || {
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&sender);
            ERC20Client::new(&token).mint(&sender, 1_000_000);
            token
        });
        let (letterbox, _) = run(&env, "founder", || {
            let letterbox = deploy_contract(&sha256_static!("letterbox"), &code);
            LetterboxClient::new(&letterbox).initialize(Terms {
                currency: Address::new(currency),
                registrar: ContractAddress::named("registrar"),
                inbox: INBOX.try_into().unwrap(),
                key_delay: TimeSpan::ZERO,
                max_age: TimeSpan::from_days(1),
                postage: 1,
                item_fee: 0,
            });
            letterbox
        });
        let mut proposed = None;
        for domain in ["example.org", "example.com"] {
            let key = key(domain);
            let (_, cost) = run(&env, "registrar", move || {
                LetterboxClient::new(&letterbox).propose_key(
                    domain.try_into().unwrap(),
                    key.selector.as_str().try_into().unwrap(),
                    BytesM(key.n.clone()),
                )
            });
            proposed = Some(cost);
        }
        run(&env, "sender", || {
            ERC20Client::new(&currency).adjust_allowance(&letterbox, 1_000_000)
        });
        (Self { env, letterbox }, proposed.unwrap())
    }

    fn client(&self) -> LetterboxClient {
        LetterboxClient::new(&self.letterbox)
    }

    fn deposit(&self, to: &str, amount: i128) -> Cost {
        let to: command::Email = to.try_into().unwrap();
        run(&self.env, "sender", || {
            self.client().deposit(to.clone(), amount)
        })
        .1
    }

    fn deliver(&self, letter: Vec<u8>) -> (Delivery, Cost) {
        assert!(letter.len() <= MAX_LETTER_BYTES as usize);
        run(&self.env, "relayer", move || {
            self.client().deliver(BytesM(letter.clone()))
        })
    }
}

// The costliest letter the contract reads: a 2048-bit signature with as many tags as it takes,
// naming as many fields as it takes, among as many fields as a letter may have, in as many bytes.
fn largest_letter() -> Vec<u8> {
    let key = key("example.com");
    let mut draft = Draft::new("alice@example.com", "send 1 to bob@example.org", "largest");
    let pads = MAX_FIELDS - 1 - draft.fields.len();
    let mut signs: Vec<String> = ["from", "to", "subject", "message-id", "date"]
        .map(String::from)
        .to_vec();
    for i in 0..pads {
        draft.fields.push((format!("X-Pad-{i}"), String::new()));
        signs.push(format!("x-pad-{i}"));
    }
    while signs.len() < MAX_SIGNED {
        signs.push("from".into());
    }
    draft.signs = signs.join(":");
    // The signature's own tags: v, a, c, d, s, t, h, bh and b, and as many more as are allowed.
    draft.extra = (0..MAX_TAGS - 9).map(|i| format!(" z{i}=y;")).collect();
    // Fill the pads, to the byte limit, with white space the signed form takes out.
    let room = MAX_LETTER_BYTES as usize - draft.sign(&key).len();
    for (i, field) in draft.fields[5..].iter_mut().enumerate() {
        let share = room / pads + usize::from(i < room % pads);
        field.1 = format!("{}x", " ".repeat(share - 1));
    }
    let letter = draft.sign(&key);
    assert_eq!(letter.len(), MAX_LETTER_BYTES as usize);
    letter
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn what_letters_cost() {
    let (f, proposed) = Fixture::new();
    let deposited = f.deposit("alice@example.com", 1_000);
    f.deposit("dave@example.org", 1_000);
    let (_, send) = f.deliver(letter("send"));
    let (_, withdraw) = f.deliver(letter("withdraw"));
    let (_, folded) = f.deliver(letter("folded"));
    let (_, small) = f.deliver(letter("small-key"));
    let (delivery, largest) = f.deliver(largest_letter());
    assert_eq!(delivery.from.as_str(), "alice@example.com");

    println!("propose a 2048-bit key: {proposed:?}");
    println!("deposit: {deposited:?}");
    println!("deliver a send, 2048-bit key: {send:?}");
    println!("deliver a withdrawal, 2048-bit key: {withdraw:?}");
    println!("deliver a folded send, 2048-bit key: {folded:?}");
    println!("deliver a send, 1024-bit key: {small:?}");
    println!("deliver the largest letter, 2048-bit key: {largest:?}");
    for cost in [&proposed, &deposited, &send, &withdraw, &folded, &small] {
        assert!(cost.gas < largest.gas);
        assert!(cost.stack < STACK);
    }
    assert!(largest.stack < STACK);
    assert!(2 * largest.gas <= DELIVER_GAS);
}
