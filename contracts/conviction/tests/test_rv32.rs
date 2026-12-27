//! A treasury run as the RV32 artifact under the guest's gas meter, with the most a proposal
//! holds staked on it. Build `conviction` and `erc20` first, then run
//! `thruput test -p conviction`.

mod common;

use common::{about, addr, call_as, start, supporter};
use conviction::growth::{MAX_HALF_LIVES, MAX_STAKE};
use conviction::*;
use erc20::ERC20Client;
use std::path::PathBuf;
use thruput_sdk::*;

const SUPPORTERS: u32 = 32;

// How much two calls that do the same work may differ in gas, for their encodings.
const GAS_TOLERANCE: u64 = 100;
const TREASURY: i128 = 1 << 100;
const HALF_LIFE: TimeSpan = TimeSpan::from_days(3);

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

#[test]
#[ignore = "run via thruput test -p conviction"]
fn guest_a_proposal_with_the_most_staked() {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    let token_code = env.setup_create_contract(&load_rv32_contract(artifact("erc20.rv32a")));
    let code = env.setup_create_contract(&load_rv32_contract(artifact("conviction.rv32a")));
    let creator = addr("creator");
    let share = MAX_STAKE / i128::from(SUPPORTERS);

    let ((stake_token, funds_token), _) = run(&env, &creator, || {
        let stake = deploy_contract(&sha256_static!("stake"), &token_code);
        let funds = deploy_contract(&sha256_static!("funds"), &token_code);
        ERC20Client::new(&stake).initialize(&creator);
        ERC20Client::new(&funds).initialize(&creator);
        for k in 0..SUPPORTERS {
            ERC20Client::new(&stake).mint(&supporter(k), share);
        }
        (stake, funds)
    });
    env.advance_block();
    let (treasury, _) = run(&env, &creator, || {
        let treasury = deploy_contract(&sha256_static!("conviction"), &code);
        ConvictionClient::new(&treasury).initialize(Terms {
            stake_token: Address::new(stake_token),
            funds_token: Address::new(funds_token),
            half_life: HALF_LIFE,
            lifetime: HALF_LIFE * u64::from(MAX_HALF_LIVES),
            max_share_bps: 2_000,
            min_support_bps: 1_000,
            min_effective_supply: 1,
            proposal_fee: 0,
        });
        ERC20Client::new(&funds_token).mint(&treasury, TREASURY);
        treasury
    });
    env.advance_block();
    for k in 0..SUPPORTERS {
        run(&env, &supporter(k), || {
            ERC20Client::new(&stake_token).adjust_allowance(&treasury, share)
        });
    }
    env.advance_block();

    let ((id, created), propose_gas) = run(&env, &addr("proposer"), || {
        let client = ConvictionClient::new(&treasury);
        let id = client.propose(0, addr("beneficiary"), TREASURY / 10, about());
        (id, get_block_timepoint())
    });

    // A supporter every half-life, each halfway through one, so that the clock does the same work
    // for every stake.
    let mut stake_gas = Vec::new();
    for k in 0..SUPPORTERS {
        env.advance_block_at(created + HALF_LIFE / 2 + HALF_LIFE * u64::from(k));
        let (_, gas) = run(&env, &supporter(k), || {
            ConvictionClient::new(&treasury).stake(id, share)
        });
        stake_gas.push(gas);
    }

    // The first supporter takes half its stake out and puts it back.
    env.advance_block();
    let (_, withdraw_gas) = run(&env, &supporter(0), || {
        ConvictionClient::new(&treasury).withdraw(id, share / 2)
    });
    env.advance_block();
    run(&env, &supporter(0), || {
        ERC20Client::new(&stake_token).adjust_allowance(&treasury, share / 2);
        ConvictionClient::new(&treasury).stake(id, share / 2)
    });

    // A tenth of the treasury, with `β` a fifth, needs `m · S · 4`: four tenths of the stake.
    env.advance_block();
    let (standing, standing_gas) = run(&env, &addr("viewer"), || {
        ConvictionClient::new(&treasury).standing(id)
    });
    assert_eq!(standing.stake, share * i128::from(SUPPORTERS));
    assert!(standing.conviction > standing.threshold.unwrap());
    let (paid, execute_gas) = run(&env, &addr("executor"), || {
        ConvictionClient::new(&treasury).execute(id)
    });
    assert_eq!(paid, TREASURY / 10);
    env.advance_block();

    let mut release_gas = Vec::new();
    for k in 0..SUPPORTERS {
        let (released, gas) = run(&env, &addr("keeper"), || {
            ConvictionClient::new(&treasury).release(id, supporter(k))
        });
        assert_eq!(released, share);
        release_gas.push(gas);
    }
    env.advance_block();
    let (left, _) = run(&env, &addr("viewer"), || {
        ERC20Client::new(&stake_token).get_balance_of(&treasury)
    });
    assert_eq!(left, 0);

    // The first stake creates the sums; the rest only add to them.
    let (stake_spread, release_spread) = (spread(&stake_gas[1..]), spread(&release_gas));
    println!(
        "gas: propose {propose_gas}, stake {stake_spread:?}, withdraw {withdraw_gas}, \
         standing {standing_gas}, execute {execute_gas}, release {release_spread:?}"
    );
    // Nothing grows with the supporters: the last stake costs what the second did, and the last
    // release what the first did.
    for (least, most) in [stake_spread, release_spread] {
        assert!(most - least < GAS_TOLERANCE, "{least} to {most}");
    }
}
