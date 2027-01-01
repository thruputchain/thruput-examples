//! The assembly compiled to RV32 and run by the mock executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. These run the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, and measure what the largest calls cost in gas. Run
//! them with `thruput test -p relay`.

mod common;
use common::*;

fn relay_hash(env: &TestEnvironmentHandle) -> ContractHash<RelayClient> {
    let artifact = load_rv32_contract("../../target/thruput/relay.rv32a");
    ContractHash::new(env.setup_create_contract(&artifact))
}

// Run `f` as `caller` in a transaction of its own, in the open block, require it to succeed, and
// return the gas it used.
fn gas(
    t: &Test,
    caller: ContractAddress,
    f: impl FnOnce(RelayClient) + std::panic::UnwindSafe,
) -> u64 {
    t.call(caller, move |c| {
        let before = stats::gas_remaining();
        f(c);
        before - stats::gas_remaining()
    })
}

#[test]
#[ignore = "run via thruput test -p relay"]
fn guest_bakery() {
    bakery(relay_hash);
}

#[test]
#[ignore = "run via thruput test -p relay"]
fn guest_crowd() {
    crowd(relay_hash, 200);
}

// A full assembly along one chain of 767 hops: seat 0 votes, and each other seat ranks the one
// before it and the two after. After the freeze, everyone ranks again and odd seats vote late.
#[test]
#[ignore = "run via thruput test -p relay"]
fn guest_costs() {
    let t = Test::new(relay_hash);
    let members = named("member", MAX_MEMBERS);
    let weights: Vec<(ContractAddress, u32)> = members.iter().map(|&m| (m, 1)).collect();
    let batch = usize::try_from(MAX_ENROLL).unwrap();
    // Keep the last measurement: the batch that fills the assembly.
    let mut enroll = 0;
    for chunk in weights.chunks(batch) {
        let enrollees: Vec<Enrollee> = chunk
            .iter()
            .map(|&(member, weight)| Enrollee { member, weight })
            .collect();
        enroll = gas(&t, who("chair"), move |c| {
            c.enroll(enrollees.try_into().unwrap());
        });
        t.next_block();
    }
    t.table(2);

    let last = MAX_MEMBERS - 1;
    let ranking_of = |seat: Seat| -> Vec<Seat> {
        [seat - 1, seat + 1, seat + 2]
            .into_iter()
            .filter(|&d| d <= last)
            .collect()
    };
    t.vote(members[0], YES).assert_success();
    // Keep the last measurements: a ranking of three, before and after the freeze, and a late vote.
    let mut delegate = 0;
    for (&member, seat) in members.iter().zip(0..).skip(1) {
        let delegates = ranking(&ranking_of(seat));
        delegate = gas(&t, member, move |c| c.delegate(delegates));
    }
    t.next_block();
    let route = gas(&t, who("viewer"), move |c| {
        c.route(last);
    });
    assert_eq!(t.route(last).hops, Some(last));

    t.at_freeze();
    let mut delegate_frozen = 0;
    for (&member, seat) in members.iter().zip(0..).skip(1) {
        let delegates = ranking(&ranking_of(seat));
        delegate_frozen = gas(&t, member, move |c| c.delegate(delegates));
    }
    t.next_block();
    let mut late = 0;
    for &member in members.iter().skip(1).step_by(2) {
        late = gas(&t, member, |c| c.vote(NO));
    }
    t.next_block();
    let preview = gas(&t, who("viewer"), |c| {
        c.preview();
    });

    t.at_close();
    let tally = gas(&t, who("teller"), |c| {
        c.tally();
    });
    t.next_block();
    let outcome = t.outcome(1).unwrap();
    let late_voters = u64::from(MAX_MEMBERS / 2);
    assert_eq!(
        outcome.totals.to_vec(),
        [u64::from(MAX_MEMBERS) - late_voters, late_voters]
    );
    assert_eq!(outcome.longest, last - 1);

    println!("enroll, {MAX_ENROLL} members: {enroll} gas");
    println!("delegate, three ranks: {delegate} gas");
    println!("delegate after the freeze: {delegate_frozen} gas");
    println!("vote, late: {late} gas");
    println!("route, {last} hops: {route} gas");
    println!("preview, {MAX_MEMBERS} members: {preview} gas");
    println!("tally, {MAX_MEMBERS} members: {tally} gas");
    assert!(enroll < 4_000_000, "{enroll}");
    for used in [delegate, delegate_frozen, late] {
        assert!(used < 300_000, "{used}");
    }
    for used in [route, preview, tally] {
        assert!(used < 40_000_000, "{used}");
    }
}
