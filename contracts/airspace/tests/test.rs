mod common;

use airspace::sky::*;
use airspace::*;
use common::*;
use erc20::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// The slot the tests book from: the fixture's sky starts in slot 0, and a flight departs at
// least 2 slots ahead.
const DEPART: u64 = 5;

/////////////////////// Booking ///////////////////////////////////////////////////////////////////

// A flight holds a spot for each cell it is in or flies to, slot by slot, and pays the price for
// each to the treasury. The spots it holds have no room left; the others are untouched.
#[test]
fn a_flight_pays_for_the_spots_it_holds() {
    let f = Fixture::new(terms(sky(8, 8, 2), 1), &["alice"]);
    let route = plan((0, 0, 0), DEPART, "EE.N");
    let quote = f.quote(route.clone());
    assert_eq!(
        quote,
        Quote {
            held: 8,
            price: 8 * PRICE,
            fee: 0,
            fits: true,
        }
    );

    let id = f.book("alice", route.clone());
    assert_eq!(id, f.id("alice", &route));
    // The booking can be read from the next block.
    f.next();
    assert_eq!(
        f.flight(id),
        Some(Flight {
            operator: addr("alice"),
            plan: route.clone(),
        })
    );
    assert_eq!(f.cash("treasury"), 8 * PRICE);
    assert_eq!(f.cash("alice"), CASH - 8 * PRICE);
    for held in sky(8, 8, 2).held(&route).unwrap() {
        assert_eq!(f.free(held), Some(0));
    }
    assert_eq!(f.free(spot(2, 0, 0, DEPART)), Some(1), "left before slot 6");
    assert_eq!(f.free(spot(0, 0, 0, DEPART + 1)), Some(1), "left in slot 5");
    assert!(!f.quote(route).fits);
}

// A booking gives notice of at least the lead, so nobody books the slot drones are already in,
// and reaches no further than the horizon.
#[test]
fn a_flight_departs_after_the_lead_and_lands_within_the_horizon() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &["alice"]);
    f.at_slot(10);
    assert_eq!(f.now(), 10);
    f.book_refused("alice", plan((0, 0, 0), 11, "E"), AirspaceError::TooSoon);
    f.book("alice", plan((0, 0, 0), 12, "E"));
    // The horizon is 60 slots: a plan arriving in slot 70 is the furthest.
    f.book_refused("alice", plan((0, 1, 0), 69, "EE"), AirspaceError::TooFar);
    f.book("alice", plan((0, 1, 0), 68, "EE"));
    assert_eq!(f.free(spot(0, 0, 0, 9)), None, "a slot that has passed");
    assert_eq!(f.free(spot(0, 0, 0, 71)), None, "a slot past the horizon");
}

#[test]
fn a_flight_stays_inside_the_sky_and_out_of_its_zones() {
    let mut zoned = sky(8, 8, 2);
    zoned.zones.0.push(Zone {
        low: cell(3, 0, 0),
        high: cell(4, 7, 0),
    });
    let f = Fixture::new(terms(zoned, 1), &["alice"]);
    f.book_refused(
        "alice",
        plan((0, 0, 0), DEPART, "S"),
        AirspaceError::OffTheMap,
    );
    f.book_refused(
        "alice",
        plan((7, 0, 1), DEPART, "E"),
        AirspaceError::OffTheMap,
    );
    // A stripe through the lower layer is closed; over it is open.
    f.book_refused(
        "alice",
        plan((2, 0, 0), DEPART, "E"),
        AirspaceError::Restricted,
    );
    f.book("alice", plan((2, 0, 0), DEPART, "UEEED"));
    assert_eq!(f.free(spot(3, 4, 0, DEPART)), Some(0));
}

// A spot takes as many flights as its cell has room for, and then no more.
#[test]
fn a_full_spot_takes_no_more_flights() {
    let f = Fixture::new(terms(sky(8, 8, 1), 2), &["alice", "bob", "carol"]);
    let corridor = plan((0, 3, 0), DEPART, "EEEE");
    f.book("alice", corridor.clone());
    f.next();
    assert_eq!(f.free(spot(2, 3, 0, DEPART + 2)), Some(1));
    f.book("bob", corridor.clone());
    f.next();
    assert_eq!(f.free(spot(2, 3, 0, DEPART + 2)), Some(0));

    // Carol's plan shares one spot with the corridor: where it crosses it, in slot 7.
    let crossing = plan((2, 1, 0), DEPART + 1, "NNN");
    assert!(!f.quote(crossing.clone()).fits);
    f.book_refused("carol", crossing, AirspaceError::Full);
    // A slot later, the corridor has moved on.
    f.book("carol", plan((2, 1, 0), DEPART + 2, "NNN"));
}

// An operator books a plan once: the flight's id is the plan's. Another operator's booking of it
// is another flight.
#[test]
fn an_operator_books_a_plan_once() {
    let f = Fixture::new(terms(sky(8, 8, 1), 2), &["alice", "bob"]);
    let route = plan((0, 0, 0), DEPART, "NNN");
    let id = f.book("alice", route.clone());
    f.next();
    f.book_refused("alice", route.clone(), AirspaceError::AlreadyBooked);
    let other = f.book("bob", route);
    assert_ne!(id, other);
}

/////////////////////// One block /////////////////////////////////////////////////////////////////

// An operator whose wallet sends one booking twice, in one block: both find no flight, and both
// would take room. The flight is written exclusively, so one lands, and the other takes nothing.
#[test]
fn a_booking_sent_twice_in_one_block_books_once() {
    let f = Fixture::new(terms(sky(8, 8, 1), 2), &["alice"]);
    let route = plan((0, 0, 0), DEPART, "EEE");
    let txs = (0..2)
        .map(|_| {
            let route = route.clone();
            f.pending("alice", move |c| {
                c.book(route);
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    assert_eq!(f.free(spot(1, 0, 0, DEPART)), Some(1));
    assert_eq!(f.cash("alice"), CASH - 7 * PRICE);
}

// Forty drones, each on its own lane, book in one block. None reads what another writes, so all
// forty land, whichever order the block puts them in.
#[test]
fn a_crowd_books_across_the_sky_in_one_block() {
    let operators = names("drone", 40);
    let people: Vec<&str> = operators.iter().map(String::as_str).collect();
    for reverse in [false, true] {
        let f = Fixture::new(terms(sky(16, 40, 1), 1), &people);
        let mut txs: Vec<_> = operators
            .iter()
            .enumerate()
            .map(|(i, who)| {
                let lane = plan((0, i as u32, 0), DEPART, &"E".repeat(15));
                f.pending(who, move |c| {
                    c.book(lane);
                })
            })
            .collect();
        if reverse {
            txs.reverse();
        }
        assert_eq!(admitted(&commit_all(txs)), 40);
        f.next();
        assert_eq!(f.cash("treasury"), 40 * 31 * PRICE);
        assert_eq!(f.free(spot(7, 39, 0, DEPART + 7)), Some(0));
        assert_eq!(f.free(spot(7, 39, 0, DEPART + 8)), Some(1));
    }
}

// Ten operators race for one corridor that has room for three, in one block. The runtime admits
// three, and turns the other seven away whole: they hold nothing, and pay nothing.
#[test]
fn a_block_that_races_for_one_corridor_is_packed_to_its_room() {
    let operators = names("drone", 10);
    let people: Vec<&str> = operators.iter().map(String::as_str).collect();
    let f = Fixture::new(terms(sky(8, 8, 1), 3), &people);
    let corridor = plan((0, 0, 0), DEPART, "EEEEEEE");
    let txs = operators
        .iter()
        .map(|who| {
            let corridor = corridor.clone();
            f.pending(who, move |c| {
                c.book(corridor);
            })
        })
        .collect();
    let results = commit_all(txs);
    assert_eq!(admitted(&results), 3);
    assert!(results[..3].iter().all(|r| *r == TryCommitResult::Ok));
    f.next();

    assert_eq!(f.cash("treasury"), 3 * 15 * PRICE);
    for (i, who) in operators.iter().enumerate() {
        let booked = f.flight(f.id(who, &corridor)).is_some();
        assert_eq!(booked, i < 3);
        assert_eq!(f.cash(who), CASH - if i < 3 { 15 * PRICE } else { 0 });
    }
    assert_eq!(f.free(spot(4, 0, 0, DEPART + 4)), Some(0));
}

// Two drones that would cross one cell in one slot, among a crowd on lanes of their own: the
// block turns away one of the two, and nobody else.
#[test]
fn a_block_turns_away_only_the_flights_that_meet() {
    let operators = names("drone", 20);
    let mut people: Vec<&str> = operators.iter().map(String::as_str).collect();
    people.extend(["north", "east"]);
    let f = Fixture::new(terms(sky(20, 20, 2), 1), &people);
    let mut txs: Vec<_> = operators
        .iter()
        .enumerate()
        .map(|(i, who)| {
            let lane = plan((0, i as u32, 1), DEPART, &"E".repeat(19));
            f.pending(who, move |c| {
                c.book(lane);
            })
        })
        .collect();
    // Below them, one flies north up column 5 and one east along row 5: both fly into cell
    // (5, 5) in slot 9.
    txs.push(f.pending("north", |c| {
        c.book(plan((5, 0, 0), DEPART, "NNNNNNNNN"));
    }));
    txs.push(f.pending("east", |c| {
        c.book(plan((0, 5, 0), DEPART, "EEEEEEEEE"));
    }));
    let results = commit_all(txs);
    assert_eq!(admitted(&results[..20]), 20);
    assert_eq!(admitted(&results[20..]), 1);
}

// A swap in mid-air: each drone flies into the cell the other leaves. Each holds the other's
// cell in that slot, so with room for one, only one of the two lands, in the same block or not.
#[test]
fn drones_cannot_swap_cells_in_mid_air() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &["alice", "bob"]);
    let (west_east, east_west) = (plan((2, 2, 0), DEPART, "E"), plan((3, 2, 0), DEPART, "W"));
    let txs = vec![
        f.pending("alice", move |c| {
            c.book(west_east);
        }),
        f.pending("bob", {
            let east_west = east_west.clone();
            move |c| {
                c.book(east_west);
            }
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    f.book_refused("bob", east_west, AirspaceError::Full);
}

// A drone may follow another along a lane, but not into the cell the other is leaving, in the
// slot it leaves: the leader holds it until the slot ends. So a cell stays between them.
#[test]
fn a_follower_keeps_a_cell_between_it_and_the_leader() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &["leader", "follower"]);
    f.book("leader", plan((1, 0, 0), DEPART, "EEEE"));
    f.next();
    f.book_refused(
        "follower",
        plan((0, 0, 0), DEPART, "EEEE"),
        AirspaceError::Full,
    );
    f.book("follower", plan((0, 0, 0), DEPART + 1, "EEEE"));
}

/////////////////////// Cancelling ////////////////////////////////////////////////////////////////

// A cancelled flight's spots have room again from the next block. A booking in the block of the
// cancellation still finds them full: what one transaction gives back, another can take only
// once the block has ended.
#[test]
fn a_cancellation_frees_the_sky_from_the_next_block() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &["alice", "bob"]);
    let route = plan((0, 0, 0), DEPART, "EEE");
    let id = f.book("alice", route.clone());
    f.next();
    f.refused("bob", AirspaceError::NotOperator, move |c| {
        c.try_cancel(id).unwrap_err()
    });

    f.cancel("alice", id);
    f.book_refused("bob", route.clone(), AirspaceError::Full);
    f.next();
    assert_eq!(f.flight(id), None);
    assert_eq!(f.free(spot(1, 0, 0, DEPART)), Some(1));
    f.book("bob", route);
    // The price is not paid back.
    assert_eq!(f.cash("alice"), CASH - 7 * PRICE);
}

// Only before it departs: once its slot has begun, the flight is in the air.
#[test]
fn a_flight_is_cancelled_before_it_departs() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &["alice"]);
    let id = f.book("alice", plan((0, 0, 0), DEPART, "EEE"));
    let early = f.book("alice", plan((0, 1, 0), DEPART + 1, "EEE"));
    f.at_slot(DEPART);
    f.refused("alice", AirspaceError::Departed, move |c| {
        c.try_cancel(id).unwrap_err()
    });
    f.cancel("alice", early);
}

// Two cancellations of one flight in one block: both find the flight, and each would give its
// room back. The flight's deletion is exclusive, so one lands, and every spot has room for one
// flight again, not two.
#[test]
fn of_two_cancellations_of_one_flight_in_one_block_one_lands() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &["alice", "bob", "carol"]);
    let route = plan((0, 0, 0), DEPART, "EEE");
    let id = f.book("alice", route.clone());
    f.next();
    let txs = vec![
        f.pending("alice", move |c| c.cancel(id)),
        f.pending("alice", move |c| c.cancel(id)),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    assert_eq!(f.free(spot(1, 0, 0, DEPART)), Some(1));
    let txs = vec![
        f.pending("bob", {
            let route = route.clone();
            move |c| {
                c.book(route);
            }
        }),
        f.pending("carol", move |c| {
            c.book(route);
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
}

/////////////////////// The ring //////////////////////////////////////////////////////////////////

// A cell has 61 rooms, one for each slot in reach, and slot `s` uses room `s % 61`. Slot
// `s + 61` comes in reach once slot `s` has passed. The first booking to reach it then resets the
// room, and stores nothing new.
#[test]
fn a_room_is_reused_once_its_slot_has_passed() {
    let f = Fixture::new(terms(sky(8, 8, 1), 2), &["alice", "bob", "carol"]);
    let ring = f.terms.horizon + 1;
    let hover = |slot: u64| plan((0, 0, 0), slot, "");
    f.book("alice", hover(DEPART));
    f.book("bob", hover(DEPART));
    f.next();
    assert_eq!(f.free(spot(0, 0, 0, DEPART)), Some(0));

    f.at_slot(DEPART);
    f.book_refused("carol", hover(DEPART + ring), AirspaceError::TooFar);
    // A slot on, the room is still set for the slot before, and full. Two bookings in one block
    // both reset it, to the same values, so both land.
    f.at_slot(DEPART + 1);
    assert_eq!(f.free(spot(0, 0, 0, DEPART + ring)), Some(2));
    let txs = vec![
        f.pending("alice", move |c| {
            c.book(hover(DEPART + ring));
        }),
        f.pending("bob", move |c| {
            c.book(hover(DEPART + ring));
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 2);
    f.next();
    assert_eq!(f.free(spot(0, 0, 0, DEPART + ring)), Some(0));
    f.book_refused("carol", hover(DEPART + ring), AirspaceError::Full);
}

/////////////////////// Routing ///////////////////////////////////////////////////////////////////

// A client works out which spots are full from the flights booked, and routes around them: here,
// a wall of flights across the lower layer, with one gap. The route it finds is the soonest, and
// the sky admits it.
#[test]
fn a_client_routes_around_booked_flights() {
    let f = Fixture::new(terms(sky(10, 10, 2), 1), &["wall", "courier"]);
    let mut seen = Occupancy::new(&f.terms);
    // Hovering drones fill column 5 of the lower layer, except row 8, for the next 20 slots.
    for y in (0..10).filter(|y| *y != 8) {
        let hover = plan((5, y, 0), DEPART, &".".repeat(20));
        f.book("wall", hover.clone());
        seen.add(&hover);
    }
    // And one stands in the upper layer, over the straight line.
    let tower = plan((5, 2, 1), DEPART, &".".repeat(20));
    f.book("wall", tower.clone());
    seen.add(&tower);
    f.next();

    let route = seen
        .route(cell(0, 2, 0), cell(9, 2, 0), DEPART, 30)
        .unwrap();
    // Up over the wall and back down, and round the tower: four more moves than the straight
    // line's nine. Through the gap would take twelve more.
    assert_eq!(route.moves.len(), 13);
    f.book("courier", route);
    // And the straight line is full.
    f.book_refused(
        "courier",
        plan((0, 2, 0), DEPART, "EEEEEEEEE"),
        AirspaceError::Full,
    );
}

/////////////////////// Records ///////////////////////////////////////////////////////////////////

// Once a flight has landed, anyone may delete its record, and takes the bounty its booking left.
// The sky needs no float for it: the bounty is what the booking paid in, and the record's storage
// comes back to the sky as the block ends. Of two clearings in one block, one lands and is paid,
// even when the sky holds enough to pay twice.
#[test]
fn a_landed_flight_is_cleared_for_its_bounty() {
    let f = Fixture::with(
        Storage::Priced,
        Code::Native,
        terms(sky(8, 8, 1), 1),
        &["alice", "bob", "carol"],
    );
    let sky_balance = f.native(&f.airspace);
    let route = plan((0, 0, 0), DEPART, "EE");
    let id = f.book("alice", route.clone());
    f.at_slot(route.arrival());
    f.refused("bob", AirspaceError::NotLanded, move |c| {
        c.try_clear(id).unwrap_err()
    });
    f.at_slot(route.arrival() + 1);
    assert_eq!(f.clear("bob", id), f.terms.item_fee);
    f.next();
    assert!(f.native(&f.airspace) >= sky_balance);

    // Another flight, and a sky with plenty, cleared twice in one block.
    let route = plan((0, 1, 0), f.now() + 2, "EE");
    let id = f.book("alice", route.clone());
    let sky = f.airspace;
    f.call("founder", move |_| {
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&sky, NATIVE / 100)
    });
    f.at_slot(route.arrival() + 1);
    let (bob, carol) = (f.native(&addr("bob")), f.native(&addr("carol")));
    let txs = vec![
        f.pending("bob", move |c| {
            c.clear(id);
        }),
        f.pending("carol", move |c| {
            c.clear(id);
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    assert_eq!(f.flight(id), None);
    assert_eq!(f.native(&addr("bob")), bob + f.terms.item_fee);
    assert_eq!(f.native(&addr("carol")), carol);
    f.refused("carol", AirspaceError::NoSuchFlight, move |c| {
        c.try_clear(id).unwrap_err()
    });
}

/////////////////////// Storage ///////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let longest = plan(
        (MAX_SIDE - 1, MAX_SIDE - 1, MAX_LAYERS - 1),
        u64::MAX,
        &"D".repeat(MAX_MOVES as usize),
    );
    let flight = Flight {
        operator: addr("alice"),
        plan: longest,
    };
    assert_eq!(encode_xdr(&flight).unwrap().len(), MAX_ITEM_BYTES as usize);
    assert!(encode_xdr(&u64::MAX).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, every booking pays for what it stores: its flight, and the rooms it is the
// first to use, and an item fee more, the bounty for clearing the flight. The sky's native balance
// never falls below what it started with. A booking that reuses rooms, or resets them for a later
// slot, pays for its flight and its bounty alone.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(
        Storage::Priced,
        Code::Native,
        terms(sky(8, 8, 1), 2),
        &["alice", "bob", "carol"],
    );
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let sky_balance = f.native(&f.airspace);
    let before = |who: &str| f.native(&addr(who));
    let (alice, bob, carol) = (before("alice"), before("bob"), before("carol"));

    // Alice is the first through 4 spots: a flight, 8 items of rooms, and the bounty.
    let route = plan((0, 0, 0), DEPART, "E.");
    assert_eq!(f.quote(route.clone()).fee, 10 * fee);
    f.book("alice", route.clone());
    f.next();
    assert_eq!(alice - f.native(&addr("alice")), 10 * fee);
    // Bob shares Alice's rooms: his flight and its bounty only.
    assert_eq!(f.quote(route.clone()).fee, 2 * fee);
    f.book("bob", route);
    f.next();
    assert_eq!(bob - f.native(&addr("bob")), 2 * fee);
    assert!(f.native(&f.airspace) >= sky_balance);

    // A ring later, Carol resets the same rooms for her own slots: her flight and its bounty.
    let ring = f.terms.horizon + 1;
    f.at_slot(DEPART + 4);
    let later = plan((0, 0, 0), DEPART + ring, "E.");
    assert_eq!(f.quote(later.clone()).fee, 2 * fee);
    f.book("carol", later);
    f.next();
    assert_eq!(carol - f.native(&addr("carol")), 2 * fee);
    assert!(f.native(&f.airspace) >= sky_balance);
}

// The sky holds no float for a block's items: its founder sent it native tokens for its terms,
// and a little over. Each booking brings the fees for what it stores in its own transaction, so
// ten bookings of 63 items each land in one block.
#[test]
fn a_block_of_bookings_brings_its_own_fees() {
    let operators = names("drone", 10);
    let people: Vec<&str> = operators.iter().map(String::as_str).collect();
    let f = Fixture::with(
        Storage::Priced,
        Code::Native,
        terms(sky(16, 16, 1), 1),
        &people,
    );
    let float = f.native(&f.airspace);
    assert!(float < f.terms.item_fee, "{float}");
    let txs = operators
        .iter()
        .enumerate()
        .map(|(i, who)| {
            let lane = plan((0, i as u32, 0), DEPART, &"E".repeat(15));
            f.pending(who, move |c| {
                c.book(lane);
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 10);
    f.next();
    assert!(f.native(&f.airspace) > float);
}

/////////////////////// Starting //////////////////////////////////////////////////////////////////

#[test]
fn a_sky_starts_once_on_terms_it_can_run() {
    let f = Fixture::new(terms(sky(8, 8, 1), 1), &[]);
    let started = f.terms.clone();
    let again = started.clone();
    f.refused("founder", AirspaceError::AlreadyInitialized, move |c| {
        c.try_initialize(again).unwrap_err()
    });

    let broken: Vec<fn(&mut Terms)> = vec![
        |t| t.sky.width = 0,
        |t| t.sky.layers = MAX_LAYERS + 1,
        |t| t.capacity = 0,
        |t| t.capacity = MAX_CAPACITY + 1,
        |t| t.origin = start() + TimeSpan::from_secs(3_600),
        |t| t.slot = TimeSpan::from_secs(0),
        |t| t.lead = 0,
        |t| t.horizon = t.lead - 1,
        |t| t.horizon = MAX_HORIZON + 1,
        |t| t.currency = Address::new(ContractAddress::default()),
        |t| t.treasury = ContractAddress::default(),
        |t| t.price = -1,
        |t| t.price = i128::MAX / 2,
        |t| t.item_fee = -1,
        |t| t.item_fee = i128::MAX / 2,
    ];
    let code = f.code;
    for (i, edit) in broken.iter().enumerate() {
        let mut terms = started.clone();
        edit(&mut terms);
        let salt = SHA256Hash::from([i as u8; 32]);
        f.call("founder", move |_| {
            let fresh = deploy_contract(&salt, &code);
            let refused = AirspaceClient::new(&fresh)
                .try_initialize(terms)
                .unwrap_err();
            assert_eq!(
                refused.try_as::<AirspaceError>(),
                Some(AirspaceError::InvalidTerms),
                "terms {i}"
            );
        });
    }
}
