//! The largest webs a tally can meet, compiled to RV32 and run by the mock executor: the same path
//! as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what a tally costs at its largest,
//! and shows that its arrays fit in the guest's memory. Run it with `thruput test -p vouch`, after
//! building `vouch` and `erc20`.

use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;
use vouch::web::{Capacities, LEVELS, MAX_MEMBERS, MAX_VOUCHES, Vouches};
use vouch::*;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

const EPOCH: TimeSpan = TimeSpan::from_secs(3_600);

fn run<T>(env: &TestEnvironmentHandle, who: &ContractAddress, f: impl Fn() -> T) -> T {
    use std::sync::{Arc, Mutex};
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    env.transact(|tx| {
        tx.call(who).run(|| {
            *Arc::clone(&out).lock().unwrap() = Some((*f)());
        })
    })
    .assert_success();
    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

// What a call took, in gas.
fn gas<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let before = stats::gas_remaining();
    let out = f();
    (out, before - stats::gas_remaining())
}

// How many members `levels` levels can hold: what a member at the top of them can pass on, and
// keep, when everyone below vouches for as many new members as they may.
fn reach(levels: usize) -> u32 {
    (0..levels)
        .map(|level| MAX_VOUCHES.pow(level as u32) as u32)
        .sum()
}

fn member(i: usize) -> ContractAddress {
    ContractAddress::named(&format!("member-{i}"))
}

struct Community {
    env: TestEnvironmentHandle,
    vouch: ContractAddress,
}

// A community on the RV32 artifacts, started at `start()` by `member(0)`.
fn start_community(capacities: Capacities) -> Community {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_hash =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/erc20.rv32a"));
    let vouch_hash =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/vouch.rv32a"));

    let seed = member(0);
    let vouch = run(&env, &seed, || {
        let token = deploy_contract(&sha256_static!("stipend"), &token_hash);
        ERC20Client::new(&token).initialize(&seed);
        let vouch = deploy_contract(&sha256_static!("vouch"), &vouch_hash);
        VouchClient::new(&vouch).initialize(Terms {
            capacities,
            epoch: EPOCH,
            vouch_fee: 0,
            stipend: Stipend {
                token: Address::new(token),
                amount: 1,
            },
        });
        vouch
    });
    env.advance_block();
    Community { env, vouch }
}

impl Community {
    fn vouch(&self, voucher: usize, named: impl IntoIterator<Item = usize>) {
        let vouch = self.vouch;
        let vouches: Vouches = named.into_iter().map(member).collect();
        run(&self.env, &member(voucher), || {
            VouchClient::new(&vouch).vouch(vouches.clone())
        });
    }

    // Tally, and return the tally and the gas it took.
    fn tally(&self) -> (Tally, u64) {
        let vouch = self.vouch;
        run(&self.env, &member(0), || {
            gas(|| VouchClient::new(&vouch).tally())
        })
    }
}

// The full web: everyone above the last level vouches for six people no one else vouches for,
// numbered level by level, so that member `i`'s vouches are `6i + 1` to `6i + 6`.
fn full_web(community: &Community) {
    let vouchers = (MAX_MEMBERS - 1) / MAX_VOUCHES;
    for voucher in 0..vouchers {
        let first = MAX_VOUCHES * voucher + 1;
        community.vouch(voucher, first..first + MAX_VOUCHES);
    }
    community.env.advance_block();
}

// Capacities that admit everyone the largest web can hold.
fn ample() -> Capacities {
    core::array::from_fn(|level| reach(LEVELS - level))
}

/// The largest web there can be, with capacities that admit everyone in it: every tally reads 43
/// lists, finds 259 members, sends 259 units of trust, and writes 259 memberships.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_largest_web_fits_the_guest_rv32() {
    let community = start_community(ample());
    full_web(&community);
    let (tally, used) = community.tally();
    println!(
        "the full web: {} members admitted, {used} gas",
        tally.members
    );
    assert_eq!(tally.members as usize, MAX_MEMBERS);
    assert!(used <= TALLY_GAS, "{used} > {TALLY_GAS}");
}

/// Webs with more than one way to send trust: vouches that reach back up and across levels as well
/// as down, at capacities from ample to tight, so that later searches reroute trust earlier ones
/// sent. They cost less than the full web, whose reads and writes, the bulk of a tally's cost, are
/// the most there can be.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn tangled_webs_fit_the_guest_rv32() {
    let mut most = 0;
    for (name, capacities) in [
        ("ample", ample()),
        ("short", [120, 12, 3, 1]),
        ("tight", [60, 4, 2, 1]),
    ] {
        // Each voucher vouches for four new members and two found already: the voucher before
        // them, and the member just found before their own first.
        let community = start_community(capacities);
        let vouchers = 43;
        let mut next = 1;
        for voucher in 0..vouchers {
            let mut named: Vec<usize> = (next..next + 4).collect();
            next += 4;
            if voucher > 0 {
                named.push(voucher - 1);
            }
            if next > 5 {
                named.push(next - 5);
            }
            community.vouch(voucher, named);
        }
        community.env.advance_block();
        let (tally, used) = community.tally();
        println!(
            "a tangled web, {name} capacities: {} members admitted, {used} gas",
            tally.members
        );
        most = most.max(used);
    }
    assert!(most <= TALLY_GAS, "{most} > {TALLY_GAS}");
}
