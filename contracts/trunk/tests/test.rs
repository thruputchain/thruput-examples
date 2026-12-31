mod common;
use common::*;

fn trunk_hash(env: &TestEnvironmentHandle) -> ContractHash<TrunkClient> {
    ContractHash::of_mock(&trunk::register_mock_contract(env))
}

/// Mill Lane, planned, with every house funded for `LANE_FUNDS`.
fn mill_lane_fixture() -> (Test, MillLane) {
    let lane = MillLane::new();
    let t = Test::with_plan(trunk_hash, &lane.plan());
    t.fund(&[lane.ana, lane.ben, lane.cal, lane.dee], LANE_FUNDS);
    (t, lane)
}

/// Bid `bids` on Mill Lane, close, settle and claim for every house. Returns the outcome.
fn run_mill_lane(t: &Test, bids: &[(ContractAddress, u32, u64)]) -> Outcome {
    for &(house, segment, amount) in bids {
        t.bid(house, segment, amount).assert_success();
    }
    t.close();
    t.settle().assert_success();
    t.at(BIDDING.as_secs() + 1);
    for &(_, segment, _) in bids {
        t.claim(segment).assert_success();
    }
    t.at(BIDDING.as_secs() + 2);
    t.outcome().unwrap()
}

#[test]
fn mill_lane_shares_its_line() {
    mill_lane(trunk_hash);
}

// Ben bids 650 for a connection worth 750, hoping to pay less. At 700 he is dropped, and without
// him the lane's 1,200 is split two ways: Ana and Cal cannot pay their parts either, and nothing
// is built. Bidding 750, Ben would have paid 700.
#[test]
fn lowballing_cuts_off_the_lowballer() {
    let (t, lane) = mill_lane_fixture();
    let outcome = run_mill_lane(&t, &lane.bids(ANA_VALUE, 650, CAL_VALUE, DEE_VALUE));
    assert!(outcome.prices.0.iter().all(Option::is_none));
    assert_eq!((outcome.cost, outcome.revenue), (0, 0));
    assert_eq!(t.balance(lane.ben), i128::from(LANE_FUNDS));
    assert_eq!(t.balance(who("builder")), 0);
}

// Dee bids 2,600 for a connection worth 1,000, to be sure of it. She is connected, and pays 2,600:
// 1,600 more than it is worth to her. Her neighbours pay less for her company.
#[test]
fn overbidding_can_cost_more_than_a_connection_is_worth() {
    let (t, lane) = mill_lane_fixture();
    let outcome = run_mill_lane(&t, &lane.bids(ANA_VALUE, BEN_VALUE, CAL_VALUE, 2_600));
    let prices = &outcome.prices.0;
    assert_eq!(prices[to_index(DEE_SEGMENT)], Some(2_600));
    assert_eq!(prices[to_index(ANA_SEGMENT)], Some(600));
    assert_eq!(prices[to_index(CAL_SEGMENT)], Some(800));
    assert_eq!(t.balance(lane.dee), i128::from(LANE_FUNDS) - 2_600);
}

#[test]
fn a_street_bids_in_one_block() {
    street(trunk_hash, MAX_SEGMENTS - 1);
}

#[test]
fn a_bid_can_be_raised_lowered_and_withdrawn() {
    let (t, lane) = mill_lane_fixture();
    let funds = i128::from(LANE_FUNDS);
    for (amount, second) in [500, 800, 300, 0].into_iter().zip(100..) {
        t.bid(lane.ana, ANA_SEGMENT, amount).assert_success();
        t.at(second);
        let escrowed = i128::from(amount);
        assert_eq!(t.bid_of(ANA_SEGMENT), amount);
        assert_eq!(
            (t.balance(lane.ana), t.held()),
            (funds - escrowed, escrowed)
        );
    }
    // Withdrawn, Ana has nothing to claim once the line is settled.
    t.close();
    t.settle().assert_success();
    t.at(BIDDING.as_secs() + 1);
    assert_eq!(
        t.claim(ANA_SEGMENT).assert_abort_as::<TrunkError>(),
        TrunkError::NothingToClaim
    );
}

// Two identical bids from one house in one block would write the same value, which merges, and
// both would take the difference. The bid is written exclusively, so the second fails at commit.
#[test]
fn a_house_bids_once_a_block() {
    let (t, lane) = mill_lane_fixture();
    t.bid(lane.ana, ANA_SEGMENT, ANA_VALUE).assert_success();
    t.bid(lane.ana, ANA_SEGMENT, ANA_VALUE)
        .assert_commit_failed();
    t.at(100);
    let escrowed = i128::from(ANA_VALUE);
    assert_eq!(t.bid_of(ANA_SEGMENT), ANA_VALUE);
    assert_eq!(
        (t.balance(lane.ana), t.held()),
        (i128::from(LANE_FUNDS) - escrowed, escrowed)
    );
}

// Two claims for one house in one block would both delete its bid, deletes merge, and both would
// pay out. The delete is exclusive, so the second fails at commit.
#[test]
fn a_bid_is_claimed_once() {
    let (t, lane) = mill_lane_fixture();
    for (house, segment, amount) in lane.bids(ANA_VALUE, BEN_VALUE, CAL_VALUE, DEE_VALUE) {
        t.bid(house, segment, amount).assert_success();
    }
    t.close();
    t.settle().assert_success();
    t.at(BIDDING.as_secs() + 1);
    t.claim(ANA_SEGMENT).assert_success();
    t.claim(ANA_SEGMENT).assert_commit_failed();
    t.at(BIDDING.as_secs() + 2);
    assert_eq!(t.balance(who("builder")), 700);
    assert_eq!(t.balance(lane.ana), i128::from(LANE_FUNDS) - 700);
    assert_eq!(
        t.claim(ANA_SEGMENT).assert_abort_as::<TrunkError>(),
        TrunkError::NothingToClaim
    );
}

// Settlement moves no money, and every settlement in a block computes the same outcome from the
// same bids. So two in one block both commit, and their writes merge into one outcome.
#[test]
fn settlements_in_one_block_merge() {
    let (t, lane) = mill_lane_fixture();
    for (house, segment, amount) in lane.bids(ANA_VALUE, BEN_VALUE, CAL_VALUE, DEE_VALUE) {
        t.bid(house, segment, amount).assert_success();
    }
    t.close();
    t.settle().assert_success();
    t.settle().assert_success();
    t.at(BIDDING.as_secs() + 1);
    assert_eq!(t.outcome().unwrap().revenue, 2_600);
    assert_eq!(
        t.settle().assert_abort_as::<TrunkError>(),
        TrunkError::AlreadySettled
    );
}

// A new segment only continues one already planned, so nobody's way to the source changes, and a
// new house only splits the segments it shares more ways. Every price falls or stays.
#[test]
fn extending_the_plan_never_raises_a_price() {
    let (t, lane) = mill_lane_fixture();
    for (house, segment, amount) in lane.bids(ANA_VALUE, BEN_VALUE, CAL_VALUE, DEE_VALUE) {
        t.bid(house, segment, amount).assert_success();
    }
    t.at(100);
    let house_segments = [ANA_SEGMENT, BEN_SEGMENT, CAL_SEGMENT, DEE_SEGMENT];
    let quotes = || house_segments.map(|segment| t.quote(segment));
    assert_eq!(quotes(), [600, 600, 800, 2_600]);
    let before = t.preview();

    // Eve, past Cal, bids too.
    let eve = who("eve");
    let eve_at = t.call(who("builder"), move |_, c| {
        c.extend(segment_from(Some(CAL_SEGMENT), 150, Some(eve)))
    });
    t.fund(&[eve], 2_000);
    t.bid(eve, eve_at, 2_000).assert_success();
    t.at(200);
    assert_eq!(quotes(), [540, 540, 540, 2_440]);
    // Dee's driveway is still too long for her bid; everyone the line reached pays less.
    let after = t.preview();
    let prices =
        |outcome: &Outcome| house_segments.map(|segment| outcome.prices.0[to_index(segment)]);
    assert_eq!(prices(&before), [Some(700), Some(700), Some(1_200), None]);
    assert_eq!(prices(&after), [Some(600), Some(600), Some(700), None]);
    assert_eq!(after.prices.0[to_index(eve_at)], Some(850));
}

#[test]
fn only_the_builder_extends_the_plan() {
    let t = Test::new(trunk_hash);
    let r = t.tx(who("ana"), |_, c| c.extend(segment_from(None, 100, None)));
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::NotBuilder);
}

#[test]
fn a_segment_continues_one_already_planned() {
    let t = Test::new(trunk_hash);
    let r = t.extend(segment_from(Some(0), 100, None));
    assert_eq!(
        r.assert_abort_as::<TrunkError>(),
        TrunkError::InvalidSegment
    );
    t.extend(segment_from(None, 100, None)).assert_success();
    t.at(2);
    t.extend(segment_from(Some(0), 100, None)).assert_success();
    t.at(3);
    let r = t.extend(segment_from(Some(2), 100, None));
    assert_eq!(
        r.assert_abort_as::<TrunkError>(),
        TrunkError::InvalidSegment
    );
}

#[test]
fn a_plan_has_at_most_max_segments() {
    let t = Test::new(trunk_hash);
    for second in 0..u64::from(MAX_SEGMENTS) {
        t.extend(segment_from(None, 1, None)).assert_success();
        t.at(2 + second);
    }
    let r = t.extend(segment_from(None, 1, None));
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::PlanFull);
}

#[test]
fn a_plan_costs_at_most_a_u64() {
    let t = Test::new(trunk_hash);
    t.extend(segment_from(None, u64::MAX - 1, None))
        .assert_success();
    t.at(2);
    t.extend(segment_from(None, 1, None)).assert_success();
    t.at(3);
    let r = t.extend(segment_from(None, 1, None));
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::PlanTooCostly);
}

#[test]
fn only_the_house_bids_for_its_segment() {
    let (t, lane) = mill_lane_fixture();
    let r = t.bid(lane.ben, ANA_SEGMENT, 800);
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::NotTheHouse);
    // Nobody lives at the junction.
    let r = t.bid(lane.ana, 0, 800);
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::NotTheHouse);
    let past_the_plan = u32::try_from(lane.plan().len()).unwrap();
    let r = t.bid(lane.ana, past_the_plan, 800);
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::NoSuchSegment);
}

#[test]
fn bidding_and_planning_stop_at_the_close() {
    let (t, lane) = mill_lane_fixture();
    t.bid(lane.ana, ANA_SEGMENT, 800).assert_success();
    assert_eq!(
        t.settle().assert_abort_as::<TrunkError>(),
        TrunkError::BiddingOpen
    );
    t.close();
    let r = t.bid(lane.ana, ANA_SEGMENT, 0);
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::BiddingClosed);
    let r = t.extend(segment_from(Some(ANA_SEGMENT), 100, None));
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::BiddingClosed);
    assert_eq!(
        t.claim(ANA_SEGMENT).assert_abort_as::<TrunkError>(),
        TrunkError::NotSettled
    );
}

#[test]
fn a_line_is_initialized_once_with_a_close_ahead() {
    let t = Test::new(trunk_hash);
    let terms = t.call(who("viewer"), |_, c| c.terms());
    let r = t.tx(who("admin"), move |_, c| c.initialize(terms));
    assert_eq!(
        r.assert_abort_as::<TrunkError>(),
        TrunkError::AlreadyInitialized
    );

    let fresh = t.call(who("admin"), |s, _| {
        let code = s.trunk.contract_hash().unwrap();
        code.deploy(&DeployNonce::new([3; 32].into()))
    });
    t.at(2);
    let r = t.tx(who("viewer"), move |_, _| fresh.client().terms());
    assert_eq!(
        r.assert_abort_as::<TrunkError>(),
        TrunkError::NotInitialized
    );
    let r = t.tx(who("admin"), move |_, _| {
        fresh.client().initialize(Terms {
            close: time(2),
            ..terms
        })
    });
    assert_eq!(r.assert_abort_as::<TrunkError>(), TrunkError::InvalidTerms);
}

// Random extensions, bids, raises and withdrawals, then a settlement and claims in random order.
// Throughout, the line holds exactly the bids not yet claimed. Once every bid is claimed, the
// builder has been paid the outcome's revenue, and each house the rest of its bids.
#[test]
fn the_line_holds_what_it_owes() {
    const FUNDS: u64 = 10_000;
    let mut rng = Rng::new(6);
    let houses = named("house", 12);
    let t = Test::new(trunk_hash);
    t.fund(&houses, FUNDS);

    let mut plan: Vec<Segment> = Vec::new();
    for second in 10..90 {
        t.at(second);
        if plan.is_empty() || (plan.len() < 24 && rng.one_in(3)) {
            let from = (!plan.is_empty() && !rng.one_in(4))
                .then(|| u32::try_from(rng.index(plan.len())).unwrap());
            let house = (!rng.one_in(3)).then(|| houses[rng.index(houses.len())]);
            let new = segment_from(from, 1 + rng.below(2_000), house);
            t.extend(new).assert_success();
            plan.push(new);
            continue;
        }
        let segment = u32::try_from(rng.index(plan.len())).unwrap();
        let Some(house) = plan[to_index(segment)].house else {
            continue;
        };
        let amount = if rng.one_in(4) { 0 } else { rng.below(3_000) };
        // What the house has escrowed at its other segments.
        let escrowed: u64 = segments(&plan)
            .filter(|&other| other != segment && plan[to_index(other)].house == Some(house))
            .map(|other| t.bid_of(other))
            .sum();
        if escrowed + amount > FUNDS {
            continue;
        }
        t.bid(house, segment, amount).assert_success();
        t.env.advance_block();
        assert_eq!(t.held(), bids_held(&t, &plan));
    }

    t.close();
    let outcome = t.call(who("settler"), |_, c| c.settle());
    assert!(outcome.revenue >= outcome.cost);
    let mut unclaimed: Vec<u32> = segments(&plan)
        .filter(|&segment| t.bid_of(segment) > 0)
        .collect();
    rng.shuffle(&mut unclaimed);
    let mut expected: Vec<i128> = houses.iter().map(|&house| t.balance(house)).collect();
    for (segment, second) in unclaimed.into_iter().zip(1..) {
        t.at(BIDDING.as_secs() + second);
        let held = t.bid_of(segment);
        let paid = t.call(who("claimer"), move |_, c| c.claim(segment));
        let owner = plan[to_index(segment)].house.unwrap();
        let owner_at = houses.iter().position(|&house| house == owner).unwrap();
        expected[owner_at] += i128::from(held - paid);
        t.env.advance_block();
        assert_eq!(t.held(), bids_held(&t, &plan));
    }
    assert_eq!(t.held(), 0);
    let revenue = i128::try_from(outcome.revenue).unwrap();
    assert_eq!(t.balance(who("builder")), revenue);
    for (&house, expected) in houses.iter().zip(expected) {
        assert_eq!(t.balance(house), expected);
    }
}

// Every segment index of `plan`.
fn segments(plan: &[Segment]) -> impl Iterator<Item = u32> + use<> {
    0..u32::try_from(plan.len()).unwrap()
}

// The bids escrowed for every segment of `plan`, as the line sees them.
fn bids_held(t: &Test, plan: &[Segment]) -> i128 {
    segments(plan)
        .map(|segment| i128::from(t.bid_of(segment)))
        .sum()
}
