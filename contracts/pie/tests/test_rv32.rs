//! A pot run as the RV32 artifact under the guest's gas meter, at the most recipients, and checked
//! against the native build. Build `pie` and `erc20` first, then run `thruput test -p pie`.

mod common;

use common::{Rng, addr, call_as, giver, start};
use erc20::ERC20Client;
use pie::split::{MAX_RECIPIENTS, PERCENT, Split};
use pie::*;
use std::path::PathBuf;
use thruput_sdk::*;

const GIVERS: u32 = 64;
const BALANCE: i128 = 1 << 100;

// The most a gift or a resplit may cost here: it writes at most four cells a recipient, however
// many gave. About twice the costliest.
const GIFT_GAS: u64 = 2_500_000;

// The most a settlement may cost here: it reads at most 100 counts and a backing a recipient,
// however many gave, and pays each recipient. About twice the costliest, and a hundredth of a
// transaction's billion.
const SETTLE_GAS: u64 = 10_000_000;

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

// `call_as`, also returning the gas `f` used.
fn run<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    who: &ContractAddress,
    f: impl FnOnce() -> T,
) -> (T, u64) {
    call_as(env, who, || {
        let before = stats::gas_remaining();
        let value = f();
        (value, before - stats::gas_remaining())
    })
}

// The least and the most of `gas`.
fn spread(gas: &[u64]) -> (u64, u64) {
    (*gas.iter().min().unwrap(), *gas.iter().max().unwrap())
}

// A split that gives every recipient something, so that a gift writes every count it can.
fn full_split(rng: &mut Rng) -> Split {
    let recipients = u32::try_from(MAX_RECIPIENTS).unwrap();
    let mut split = Split::from_slice(&[1; MAX_RECIPIENTS]).unwrap();
    for _ in 0..PERCENT - recipients {
        split[usize::try_from(rng.below(8)).unwrap()] += 1;
    }
    split
}

struct Costs {
    give: Vec<u64>,
    give_again: Vec<u64>,
    resplit: Vec<u64>,
    quote: u64,
    settle: u64,
}

// Every giver gives, resplits and gives again, a block each, and the pot is settled. Runs on
// whichever code `token_code` and `code` are, native or RV32.
fn scenario(
    env: &TestEnvironmentHandle,
    token_code: SHA256Hash,
    code: SHA256Hash,
) -> (Settlement, Costs) {
    env.advance_block_at(start());
    let creator = addr("creator");
    let (token, _) = run(env, &creator, move || {
        let token = deploy_contract(&sha256_static!("token"), &token_code);
        ERC20Client::new(&token).initialize(&creator);
        for k in 0..GIVERS {
            ERC20Client::new(&token).mint(&giver(k), BALANCE);
        }
        token
    });
    env.advance_block();
    let recipients: Vec<ContractAddress> = (0..MAX_RECIPIENTS)
        .map(|k| addr(&format!("cause-{k}")))
        .collect();
    let closes = start() + TimeSpan::from_days(1);
    let terms = Terms {
        token: Address::new(token),
        recipients: Recipients::from_slice(&recipients).unwrap(),
        closes,
        min_gift: 1,
    };
    let (pie, _) = run(env, &creator, move || {
        let pie = deploy_contract(&sha256_static!("pie"), &code);
        PieClient::new(&pie).initialize(terms);
        pie
    });
    env.advance_block();
    for k in 0..GIVERS {
        run(env, &giver(k), move || {
            ERC20Client::new(&token).adjust_allowance(&pie, BALANCE)
        });
    }

    // Every giver in turn, a block each, makes a gift of a random amount for a random split, or a
    // resplit, through `act`. Returns the gas each used.
    let mut rng = Rng(0x5eed_2001);
    let mut turn = |act: fn(PieClient, i128, Split)| -> Vec<u64> {
        (0..GIVERS)
            .map(|k| {
                env.advance_block();
                let amount = i128::from(rng.between(1, 1 << 60));
                let split = full_split(&mut rng);
                let (_, gas) = run(env, &giver(k), move || {
                    act(PieClient::new(&pie), amount, split)
                });
                gas
            })
            .collect()
    };
    let give = turn(|pie, amount, split| pie.give(amount, split));
    let resplit = turn(|pie, _, split| pie.resplit(split));
    let give_again = turn(|pie, amount, split| pie.give(amount, split));
    env.advance_block();
    let (quote, quote_gas) = run(env, &addr("viewer"), move || PieClient::new(&pie).quote());

    env.advance_block_at(closes);
    let (settlement, settle_gas) =
        run(env, &addr("settler"), move || PieClient::new(&pie).settle());
    assert_eq!(settlement, quote);
    assert_eq!(settlement.paid.iter().sum::<i128>(), settlement.pot);
    env.advance_block();
    let (left, _) = run(env, &addr("viewer"), move || {
        ERC20Client::new(&token).get_balance_of(&pie)
    });
    assert_eq!(left, 0);
    let costs = Costs {
        give,
        give_again,
        resplit,
        quote: quote_gas,
        settle: settle_gas,
    };
    (settlement, costs)
}

#[test]
#[ignore = "run via thruput test -p pie"]
fn guest_a_crowd_at_the_most_recipients() {
    let guest = TestEnvironment::no_cost();
    let token_code = guest.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = guest.setup_create_contract(&load_rv32_contract(artifact("pie.rv32a")));
    let (settlement, costs) = scenario(&guest, token_code, code);

    // The native build, on the same gifts, pays the same to the unit.
    let host = TestEnvironment::no_cost();
    let host_code = register_mock_contract(&host);
    let host_token_code = erc20::register_mock_contract(&host);
    let (expected, _) = scenario(&host, *host_token_code.as_hash(), *host_code.as_hash());
    assert_eq!(settlement, expected);

    let (give, give_again, resplit) = (
        spread(&costs.give),
        spread(&costs.give_again),
        spread(&costs.resplit),
    );
    println!(
        "gas: give {give:?}, give again {give_again:?}, resplit {resplit:?}, quote {}, settle {}",
        costs.quote, costs.settle
    );
    for (_, most) in [give, give_again, resplit] {
        assert!(most < GIFT_GAS, "a gift took {most}");
    }
    assert!(costs.settle < SETTLE_GAS, "settling took {}", costs.settle);
}
