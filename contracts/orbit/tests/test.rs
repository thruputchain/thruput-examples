//! The world, run natively: launches, pushes from a crowd in one block, the crank, losses,
//! payouts, and what each call pays for.

mod common;

use common::*;
use orbit::physics::{Body, Fate, MAX_SATELLITES};
use orbit::*;
use std::panic::AssertUnwindSafe;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::event::Topic;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

fn bodies(f: &Fixture) -> [Option<Body>; MAX_SATELLITES] {
    f.sky().map(|s| s.map(|s| s.body))
}

// One satellite on the ring, placed in tick 1.
fn one_up(players: &[&str]) -> Fixture {
    let f = Fixture::new(players);
    f.at(0, 5);
    assert_eq!(f.launch(players[0], ring(8)), 1);
    f.at(1, 0);
    assert_eq!(f.crank(players[0]), 1);
    f.next();
    f
}

// A launch is queued for the next tick, and the crank in that tick places it. From then on, the
// sky is exactly what the physics computes.
#[test]
fn a_launch_is_placed_in_the_next_tick_and_flies_as_the_physics_says() {
    let f = Fixture::new(&["alice"]);
    f.at(0, 5);
    assert_eq!(f.launch("alice", circular(1 << 28)), 1);
    f.next();
    assert_eq!(f.pot(), LAUNCH_FEE);
    assert_eq!(f.seats(), MAX_SATELLITES as i128 - 1);

    // Nothing is owed in tick 0, so a crank does nothing.
    assert_eq!(f.crank("alice"), 0);
    f.next();
    assert_eq!(f.world().live, 0);

    f.at(1, 0);
    let placed = f.call("alice", |c| c.crank());
    placed.assert_emitted(&f.orbit, |e: &TypedEvent<Launched>| {
        (e.payload().slot, e.payload().tick) == (0, 1)
            && e.topic(2) == Some(addr("alice").as_ref().try_into().unwrap())
    });
    f.next();
    let mut sky = [None; MAX_SATELLITES];
    sky[0] = Some(circular(1 << 28));
    assert_eq!(bodies(&f), expected(sky, 1));
    assert_eq!(
        f.world(),
        World {
            tick: 1,
            next_id: 2,
            live: 1
        }
    );

    // One orbit is 64 ticks. A crank does 8 at a time.
    f.at(65, 0);
    for to in (9..=65).step_by(MAX_TICKS_PER_CRANK as usize) {
        assert_eq!(f.crank("alice"), to);
        f.next();
    }
    // Placed in tick 1, it has flown 65 ticks: one orbit, and one tick more.
    assert_eq!(f.satellite(0).body, expected(sky, 65)[0].unwrap());
    let lap = expected(sky, 64)[0].unwrap();
    assert!(
        (lap.x - (1 << 28)).abs() < 1 << 22 && lap.y.abs() < 1 << 23,
        "{lap:?}"
    );
}

// Forty players push one satellite in one block, and all forty commit, in either order: each adds
// to the cell for the next tick, and the runtime merges the additions. More pushes in a later
// block of the same tick add to the same cell. The crank applies the sum.
#[test]
fn a_crowd_pushes_one_satellite_in_one_block_and_the_pushes_add_up() {
    let crowd = names("pusher", 40);
    let players: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let push = |i: usize| ((i as i32 % 7) * 3 - 9, 5 - (i as i32 % 4) * 4);
    let (sum_dx, sum_dy) = (0..45)
        .map(push)
        .fold((0, 0), |(x, y), (dx, dy)| (x + dx, y + dy));

    let mut results = vec![];
    for order in [false, true] {
        let f = one_up(&players);
        let before = f.satellite(0);
        f.at(1, 2);
        let mut who: Vec<usize> = (0..40).collect();
        if order {
            who.reverse();
        }
        let txs = who
            .iter()
            .map(|&i| {
                let (dx, dy) = push(i);
                f.pending(players[i], move |c| {
                    c.push(0, 1, dx, dy);
                })
            })
            .collect();
        assert_eq!(admitted(&commit_all(txs)), 40);
        f.next();
        for i in 40..45 {
            let (dx, dy) = push(i);
            assert_eq!(f.push(players[i - 40], 0, 1, dx, dy), 2);
        }
        f.next();
        assert_eq!(
            f.pending_pushes(0, 2),
            Pending {
                dx: sum_dx as i64,
                dy: sum_dy as i64
            }
        );

        f.at(2, 0);
        f.crank("pusher-0");
        f.next();
        let mut pushed = before.body;
        pushed.vx += sum_dx as i64 * PUSH_UNIT;
        pushed.vy += sum_dy as i64 * PUSH_UNIT;
        let mut sky = [None; MAX_SATELLITES];
        sky[0] = Some(pushed);
        assert_eq!(bodies(&f), expected(sky, 1));
        results.push(f.satellite(0));
    }
    assert_eq!(results[0], results[1]);
}

// Pushes in a tick add up before they act, so a push and its opposite, in one block, leave the
// orbit as if neither had been made. Both are paid for.
#[test]
fn opposite_pushes_in_one_tick_cancel() {
    let f = one_up(&["attacker", "defender"]);
    let mut sky = [None; MAX_SATELLITES];
    sky[0] = Some(f.satellite(0).body);
    let attacker = f.native(&addr("attacker"));
    f.at(1, 2);
    let txs = vec![
        f.pending("attacker", |c| {
            c.push(0, 1, -(MAX_PUSH as i32), 700);
        }),
        f.pending("defender", |c| {
            c.push(0, 1, MAX_PUSH as i32, -700);
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 2);
    f.at(5, 0);
    f.crank("defender");
    f.next();
    assert_eq!(bodies(&f), expected(sky, 4));
    let units = i128::from(MAX_PUSH + 700);
    assert_eq!(attacker - f.native(&addr("attacker")), units * PUSH_PRICE);
}

// Forty launches in one block find 32 seats. The runtime admits the 32 and leaves the rest out
// of the block, with nothing written, so every queued launch has a slot when its tick comes.
#[test]
fn a_full_sky_turns_away_launches_when_the_block_is_packed() {
    let crowd = names("launcher", 40);
    let players: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let f = Fixture::new(&players);
    f.at(0, 5);
    let txs = (0..40)
        .map(|i| {
            f.pending(players[i], move |c| {
                c.launch(ring(i % MAX_SATELLITES));
            })
        })
        .collect();
    let results = commit_all(txs);
    assert_eq!(admitted(&results), MAX_SATELLITES);
    assert!(
        results[MAX_SATELLITES..]
            .iter()
            .all(|r| *r != TryCommitResult::Ok)
    );
    f.next();
    assert_eq!(f.seats(), 0);
    assert_eq!(f.pot(), MAX_SATELLITES as i128 * LAUNCH_FEE);

    // A launch in a later block is turned away too.
    let late = f.pending("launcher-39", |c| {
        c.launch(ring(3));
    });
    assert_ne!(commit_all(vec![late])[0], TryCommitResult::Ok);

    f.at(1, 0);
    f.crank("launcher-0");
    f.next();
    let world = f.world();
    assert_eq!((world.live, world.next_id), (32, 33));
    assert!(f.sky().iter().all(Option::is_some));
}

// Satellites are lost when they fall in, escape, or collide. Each loss gives its seat back.
#[test]
fn falls_escapes_and_collisions_lose_satellites_and_free_seats() {
    let f = Fixture::new(&["faller", "escaper", "left", "right", "cranker"]);
    f.at(0, 5);
    let r = 1i64 << 28;
    let launches = [
        (
            "faller",
            Body {
                x: 1 << 27,
                y: 0,
                vx: 0,
                vy: 0,
            },
        ),
        // Twice circular speed is faster than escape speed, which is the square root of two
        // times as fast.
        (
            "escaper",
            Body {
                x: 0,
                y: -r,
                vx: 2 * circular(r).vy,
                vy: 0,
            },
        ),
        // Mirror images, which meet at the top of their circle.
        ("right", circular(r)),
        (
            "left",
            Body {
                x: -r,
                ..circular(r)
            },
        ),
    ];
    for (who, body) in launches {
        f.launch(who, body);
    }
    f.next();
    assert_eq!(f.seats(), 28);

    f.at(30, 0);
    let mut lost: Vec<(Topic, Fate)> = vec![];
    while f.world().tick < 30 {
        let result = f.call("cranker", |c| c.crank());
        f.next();
        lost.extend(
            result
                .filter_events::<Lost>(&f.orbit)
                .iter()
                .map(|e| (*e.topic(2).unwrap(), e.payload().fate)),
        );
    }
    lost.sort_by_key(|(_, fate)| *fate as u32);
    let owner = |name: &str| -> Topic { addr(name).as_ref().try_into().unwrap() };
    assert_eq!(lost.len(), 4);
    assert_eq!(lost[0], (owner("faller"), Fate::Fell));
    assert_eq!(lost[1], (owner("escaper"), Fate::Escaped));
    assert_eq!(
        &lost[2..].iter().map(|l| l.1).collect::<Vec<_>>(),
        &[Fate::Collided; 2]
    );
    f.next();
    assert_eq!(f.world().live, 0);
    assert_eq!(f.seats(), MAX_SATELLITES as i128);
    assert!(f.sky().iter().all(Option::is_none));
}

// A launch and a crank in one block both commit. The launch is for the next tick, so the crank
// leaves it in the queue, and the next tick's crank places it. Pushes in the crank's block do
// not conflict with it either: they land in a later tick than any the crank reads.
#[test]
fn a_crank_commits_alongside_launches_and_pushes() {
    let f = one_up(&["alice", "bob", "carol"]);
    f.at(2, 0);
    let txs = vec![
        f.pending("alice", |c| {
            c.launch(ring(20));
        }),
        f.pending("bob", |c| {
            c.crank();
        }),
        f.pending("carol", |c| {
            c.push(0, 1, 10, 10);
        }),
    ];
    assert_eq!(admitted(&commit_all(txs)), 3);
    f.next();
    assert_eq!(f.world().tick, 2);
    assert_eq!(f.world().live, 1);
    assert_eq!(f.pending_pushes(0, 3), Pending { dx: 10, dy: 10 });

    f.at(3, 0);
    f.crank("bob");
    f.next();
    assert_eq!(f.world().live, 2);
    assert_eq!(f.satellite(1).born, 3);
}

// Two cranks in one block would integrate the same ticks and pay twice. Each locks the world, so
// the runtime admits one and leaves the other out.
#[test]
fn of_two_cranks_in_one_block_one_commits() {
    let f = one_up(&["alice", "bob"]);
    f.at(3, 0);
    let txs = vec![
        f.pending("alice", |c| {
            c.crank();
        }),
        f.pending("bob", |c| {
            c.crank();
        }),
    ];
    let results = commit_all(txs);
    assert_eq!(results[0], TryCommitResult::Ok);
    assert_ne!(results[1], TryCommitResult::Ok);
    f.next();
    assert_eq!(f.world().tick, 3);
}

// Each tick pays 1/1,024 of the pot: an eighth to the crank, and the rest split equally among the
// satellites up. An owner of two gets two shares, and claims them.
#[test]
fn survivors_share_the_payout_and_the_cranker_keeps_an_eighth() {
    let f = Fixture::new(&["alice", "bob", "carol"]);
    f.at(0, 5);
    f.launch("alice", ring(0));
    f.launch("alice", ring(10));
    f.launch("bob", ring(20));
    f.next();
    let pot = 3 * LAUNCH_FEE;
    assert_eq!(f.pot(), pot);
    let carol = f.native(&addr("carol"));

    f.at(1, 0);
    f.crank("carol");
    f.next();
    let payout = pot >> PAYOUT_SHIFT;
    let cut = payout >> CRANK_SHIFT;
    let share = (payout - cut) / 3;
    assert_eq!(f.native(&addr("carol")) - carol, cut);
    assert_eq!(f.earnings("alice"), 2 * share);
    assert_eq!(f.earnings("bob"), share);
    assert_eq!(f.pot(), pot - cut - 3 * share);

    let alice = f.native(&addr("alice"));
    assert_eq!(f.claim("alice"), 2 * share);
    f.next();
    assert_eq!(f.native(&addr("alice")) - alice, 2 * share);
    assert_eq!(f.earnings("alice"), 0);
    f.refused("alice", OrbitError::NothingToClaim, |c| {
        c.try_claim().unwrap_err()
    });
    f.refused("carol", OrbitError::NothingToClaim, |c| {
        c.try_claim().unwrap_err()
    });
}

// A push lands in the next tick, in a cell that tick shares with the tick RING before it. Once
// the world is that far behind, pushes wait for a crank; any crank lets them in again.
#[test]
fn a_world_left_behind_takes_no_pushes_until_cranked() {
    let f = one_up(&["alice", "bob"]);
    // The world is at tick 1. In tick RING, a push lands in tick RING + 1, which is allowed.
    f.at(RING, 0);
    assert_eq!(f.push("alice", 0, 1, 1, 0), RING + 1);
    f.at(RING + 1, 0);
    f.refused("alice", OrbitError::Behind, |c| {
        c.try_push(0, 1, 1, 0).unwrap_err()
    });
    f.crank("bob");
    f.next();
    assert_eq!(f.push("alice", 0, 1, 1, 0), RING + 2);
}

// An empty sky has nothing to integrate, so a crank skips straight to the clock. A busy one is
// cranked 8 ticks at a time.
#[test]
fn an_empty_sky_is_skipped_and_a_busy_one_is_cranked_8_ticks_at_a_time() {
    let f = Fixture::new(&["alice"]);
    f.at(1_000, 0);
    assert_eq!(f.crank("alice"), 1_000);
    f.next();
    f.launch("alice", ring(0));
    // Skipped up to the launch's tick, then 8 ticks from there.
    f.at(1_100, 0);
    assert_eq!(f.crank("alice"), 1_008);
    f.next();
    assert_eq!(f.crank("alice"), 1_016);
    f.next();
    assert_eq!(f.satellite(0).born, 1_001);
}

// A push names its satellite's slot and id. If the satellite is lost before the push lands, the
// push is lost with it: a new satellite in the same slot is not pushed.
#[test]
fn a_push_follows_its_satellite_and_not_its_slot() {
    let f = Fixture::new(&["alice", "bob"]);
    f.at(0, 5);
    // At rest at the inner edge of the launch ring, it falls into the star in its second tick.
    let doomed = Body {
        x: LAUNCH_MIN,
        y: 0,
        vx: 0,
        vy: 0,
    };
    f.launch("alice", doomed);
    f.at(1, 0);
    f.crank("alice");
    f.next();
    assert_eq!(f.satellite(0).id, 1);
    f.refused("bob", OrbitError::NoSuchSatellite, |c| {
        c.try_push(0, 2, 1, 1).unwrap_err()
    });
    f.refused("bob", OrbitError::NoSuchSatellite, |c| {
        c.try_push(1, 1, 1, 1).unwrap_err()
    });
    f.refused("bob", OrbitError::NoSuchSatellite, |c| {
        c.try_push(32, 1, 1, 1).unwrap_err()
    });

    // In tick 2, before it is cranked, a push for tick 3. Tick 2 loses the satellite.
    f.at(2, 0);
    assert_eq!(f.push("bob", 0, 1, 500, 500), 3);
    f.next();
    f.crank("alice");
    f.next();
    assert_eq!(f.satellite(0).id, 0);
    // A new satellite takes slot 0 in tick 3, where the push was to land.
    f.launch("alice", ring(4));
    f.at(3, 0);
    f.crank("alice");
    f.next();
    let mut sky = [None; MAX_SATELLITES];
    sky[0] = Some(ring(4));
    assert_eq!(f.satellite(0).id, 2);
    assert_eq!(bodies(&f), expected(sky, 1));
}

#[test]
fn bad_terms_launches_and_pushes_are_refused() {
    let f = one_up(&["alice"]);
    let terms = f
        .call("viewer", |c| c.config())
        .assert_return_as::<Config>()
        .terms;
    f.refused("alice", OrbitError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });

    let launch = |body: Body| {
        f.refused("alice", OrbitError::InvalidLaunch, move |c| {
            c.try_launch(body).unwrap_err()
        });
    };
    launch(circular(LAUNCH_MIN - 1));
    launch(circular(LAUNCH_MAX + 1));
    launch(Body {
        x: LAUNCH_MAX,
        y: LAUNCH_MAX,
        ..circular(LAUNCH_MAX)
    });
    launch(Body {
        vx: MAX_LAUNCH_SPEED + 1,
        ..circular(LAUNCH_MIN)
    });
    launch(Body {
        vy: -MAX_LAUNCH_SPEED - 1,
        ..circular(LAUNCH_MIN)
    });
    // The most negative integers have no absolute value in their own type: `i64::MIN.abs()`
    // overflows, and wraps to a negative number on a chain.
    for body in [
        Body {
            vx: i64::MIN,
            ..circular(LAUNCH_MIN)
        },
        Body {
            vy: i64::MIN,
            ..circular(LAUNCH_MIN)
        },
        Body {
            x: i64::MIN,
            ..circular(LAUNCH_MIN)
        },
        Body {
            y: i64::MIN,
            ..circular(LAUNCH_MIN)
        },
    ] {
        launch(body);
    }

    for (dx, dy) in [
        (0, 0),
        (MAX_PUSH as i32 + 1, 0),
        (0, -(MAX_PUSH as i32) - 1),
    ] {
        f.refused("alice", OrbitError::InvalidPush, move |c| {
            c.try_push(0, 1, dx, dy).unwrap_err()
        });
    }
}

#[test]
fn a_world_starts_once_on_good_terms() {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    env.advance_block_at(start());
    let good = Terms {
        tick: TimeSpan::from_secs(1),
        launch_fee: 0,
        push_price: 0,
        prices: Prices {
            item: 0,
            per_byte: 0,
            queue_entry: 0,
        },
    };
    let bad = [
        Terms {
            tick: TimeSpan::from_secs(1) - TimeSpan::new(1),
            ..good
        },
        Terms {
            launch_fee: -1,
            ..good
        },
        Terms {
            launch_fee: MAX_LAUNCH_FEE + 1,
            ..good
        },
        Terms {
            push_price: -1,
            ..good
        },
        Terms {
            push_price: MAX_PUSH_PRICE + 1,
            ..good
        },
    ];
    env.transact(|tx| {
        tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
            let orbit =
                OrbitClient::new(&deploy_contract(&sha256_static!("orbit"), code.as_hash()));
            assert_eq!(
                orbit.try_crank().unwrap_err().try_as(),
                Some(OrbitError::NotInitialized)
            );
            for terms in bad {
                assert_eq!(
                    orbit.try_initialize(terms).unwrap_err().try_as(),
                    Some(OrbitError::InvalidTerms)
                );
            }
            orbit.initialize(good);
        }))
    })
    .assert_success();
}

// Under the network's storage prices, every call pays for what it stores. The world's own
// tokens, left over after it started, never go toward storage that players add, so it always
// holds the pot and everything owed.
#[test]
fn callers_pay_for_what_they_store() {
    let players = ["alice", "bob", "carol", "dave", "erin", "frank"];
    let f = Fixture::with(Storage::Priced, Code::Native, &players);
    assert!(f.prices.item > 0 && f.prices.per_byte > 0 && f.prices.queue_entry > 0);
    let covered = |f: &Fixture| {
        let owed = f.pot() + players.iter().map(|p| f.earnings(p)).sum::<i128>();
        let held = f.native(&f.orbit);
        assert!(
            held >= f.started_with + owed,
            "{held} < {} + {owed}",
            f.started_with
        );
    };

    let alice = f.native(&addr("alice"));
    f.at(0, 5);
    // Launches from several players in one block, each of which may start the queue's block.
    let txs = (0..6)
        .map(|i| {
            f.pending(players[i % 3], move |c| {
                c.launch(ring(i));
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 6);
    f.next();
    covered(&f);
    assert_eq!(
        alice - f.native(&addr("alice")),
        2 * (LAUNCH_FEE + f.prices.launch())
    );

    f.at(1, 0);
    f.crank("carol");
    f.next();
    covered(&f);
    f.push("bob", 0, 1, 100, -100);
    f.launch("carol", ring(30));
    f.next();
    covered(&f);
    f.at(40, 0);
    f.crank("alice");
    f.next();
    covered(&f);
    for who in &players[..3] {
        f.claim(who);
    }
    f.next();
    covered(&f);

    // Launches alone in their blocks, each by an owner new to the world, each cranked into place.
    for (i, who) in ["dave", "erin", "frank"].into_iter().enumerate() {
        let tick = 50 + 2 * i as u64;
        f.at(tick, 0);
        f.launch(who, ring(10 + i));
        f.at(tick + 1, 0);
        f.crank("alice");
        f.next();
        covered(&f);
    }
}

// The storage fees are for the largest values the world stores.
#[test]
fn stored_values_fit_their_fees() {
    let extreme = Body {
        x: i64::MIN,
        y: i64::MIN,
        vx: i64::MIN,
        vy: i64::MIN,
    };
    let satellite = Satellite {
        id: u32::MAX,
        owner: addr("owner"),
        born: u64::MAX,
        body: extreme,
    };
    let flight = Flight {
        satellites: [satellite; FLIGHT_SIZE],
    };
    assert!(encode_xdr(&flight).unwrap().len() <= FLIGHT_BYTES as usize);
    let config = Config {
        terms: Terms {
            tick: TimeSpan::new(u64::MAX),
            launch_fee: MAX_LAUNCH_FEE,
            push_price: MAX_PUSH_PRICE,
            prices: Prices {
                item: u64::MAX,
                per_byte: u32::MAX,
                queue_entry: u64::MAX,
            },
        },
        origin: TimePoint::new(u64::MAX),
    };
    assert!(encode_xdr(&config).unwrap().len() <= HEADER_BYTES as usize);
    let world = World {
        tick: u64::MAX,
        next_id: u32::MAX,
        live: u32::MAX,
    };
    assert!(encode_xdr(&world).unwrap().len() <= HEADER_BYTES as usize);
    // A queued launch fits a queue entry, which is at most 256 bytes.
    let launch = Launch {
        tick: u64::MAX,
        owner: addr("owner"),
        body: extreme,
    };
    assert!(encode_xdr(&launch).unwrap().len() <= 256);
}

// `sky` lists the satellites up, sixteen slots at a time, as `satellite` sees them.
#[test]
fn the_sky_lists_every_satellite_up() {
    let players = ["alice", "bob"];
    let f = Fixture::new(&players);
    fill(&f, &players, 1);
    let sky = |flight: u32| -> Vec<Sighting> {
        f.call("viewer", move |c| c.sky(flight))
            .assert_return_as::<VecM<Sighting, 16>>()
            .0
    };
    let listed: Vec<Sighting> = [0, 2].into_iter().flat_map(sky).collect();
    assert_eq!(listed.len(), MAX_SATELLITES);
    for (slot, sighting) in listed.iter().enumerate() {
        let satellite = f.satellite(slot as u32);
        assert_eq!(sighting.slot, slot as u32);
        assert_eq!((sighting.id, sighting.body), (satellite.id, satellite.body));
    }
    assert!(sky(4).is_empty());
}

// What `initialize` stores costs the world no more than `Prices::world` says.
#[test]
fn a_world_costs_what_its_prices_say_to_start() {
    let env = TestEnvironment::default();
    let founder = addr("founder");
    for who in [founder, addr("viewer"), ADDRESS_NATIVE_TOKEN] {
        env.setup_grant_storage_tokens(&who, NATIVE as i64);
    }
    let model = env.get_current_cost_model().as_xdr();
    let prices = Prices {
        item: model.base_data_item_cost,
        per_byte: model.bytestring_cost_per_byte,
        queue_entry: model.rcq_cost_per_entry,
    };
    let code = register_mock_contract(&env);
    env.advance_block_at(start());
    let mut orbit = founder;
    env.transact(|tx| {
        tx.call(&founder).run(AssertUnwindSafe(|| {
            orbit = deploy_contract(&sha256_static!("orbit"), code.as_hash());
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&orbit, NATIVE / 100);
        }))
    })
    .assert_success();
    env.advance_block();
    let balance = || {
        let r = env.transact(|tx| {
            tx.call(&addr("viewer"))
                .run(move || ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&orbit))
        });
        r.assert_success();
        r.assert_return_as::<i128>()
    };
    let before = balance();
    let terms = Terms {
        tick: TimeSpan::from_secs(TICK),
        launch_fee: LAUNCH_FEE,
        push_price: PUSH_PRICE,
        prices,
    };
    env.transact(|tx| {
        tx.call(&founder)
            .run(move || OrbitClient::new(&orbit).initialize(terms))
    })
    .assert_success();
    env.advance_block();
    let stored = before - balance();
    assert!(
        stored > 0 && stored <= prices.world(),
        "{stored} > {}",
        prices.world()
    );
}
