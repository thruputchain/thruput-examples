//! The heaviest calls, run in the RV32 guest: cranks over a full sky, quiet and pushed, and a
//! push, a launch and a claim. The same calls run natively, and the guest must reach exactly the
//! sky the native build does.
//!
//! Run with `thruput test -p orbit`, which builds the artifact first.

mod common;

use common::*;
use orbit::physics::{Body, MAX_SATELLITES};
use orbit::*;

// A full sky with a different owner for each satellite: the most owners a crank pays.
fn owners() -> Vec<String> {
    names("owner", MAX_SATELLITES)
}

// What each call spent, by name.
type Gas = [(&'static str, u64); 6];

// Queue a full sky, each satellite with its own owner, and let it wait so that one crank places it
// and integrates as many ticks as a crank does. Then push every satellite in every tick the next
// crank integrates, and crank those, and then one more tick. Then push, launch and claim. Return
// the sky and the gas each call spent.
fn heaviest(code: Code) -> ([Option<Satellite>; MAX_SATELLITES], Gas) {
    let owners = owners();
    let players: Vec<&str> = owners.iter().map(String::as_str).collect();
    let f = Fixture::with(Storage::Free, code, &players);
    f.at(0, 5);
    let launches = (0..MAX_SATELLITES)
        .map(|i| {
            f.pending(players[i], move |c| {
                c.launch(ring(i));
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(launches)), MAX_SATELLITES);

    let placed = MAX_TICKS_PER_CRANK;
    f.at(placed, 0);
    let quiet = f.gas("owner-0", |c| {
        assert_eq!(c.crank(), placed);
    });
    f.next();
    assert_eq!(f.world().live, MAX_SATELLITES as u32);

    // Pushes on every satellite in each of the next 8 ticks, sent before any of them is cranked.
    for tick in placed..placed + RING {
        f.at(tick, 2);
        let pushes = (0..MAX_SATELLITES)
            .map(|slot| {
                f.pending(players[slot], move |c| {
                    c.push(slot as u32, slot as u32 + 1, 3, -2);
                })
            })
            .collect();
        assert_eq!(admitted(&commit_all(pushes)), MAX_SATELLITES);
    }
    f.at(placed + RING, 0);
    let busy = f.gas("owner-0", |c| {
        assert_eq!(c.crank(), placed + RING);
    });
    f.next();
    assert_eq!(f.world().live, MAX_SATELLITES as u32);

    // The steady state: a crank in every tick, with nobody pushing.
    f.at(placed + RING + 1, 0);
    let steady = f.gas("owner-0", |c| {
        assert_eq!(c.crank(), placed + RING + 1);
    });
    f.next();

    let push = f.gas("owner-1", |c| {
        c.push(5, 6, 300, -200);
    });
    f.next();
    // A full sky turns away a launch when the block is packed, so measure one in an empty
    // world: what a launch does does not depend on how full the sky is.
    let fresh = Fixture::with(Storage::Free, code, &players);
    fresh.at(0, 5);
    let launch = fresh.gas("owner-2", |c| {
        c.launch(ring(3));
    });
    // The guest, where overflow wraps, refuses a launch whose speed has no absolute value in an
    // `i64`, as the native build does.
    fresh.refused("owner-2", OrbitError::InvalidLaunch, |c| {
        c.try_launch(Body {
            vx: i64::MIN,
            ..ring(3)
        })
        .unwrap_err()
    });

    let claim = f.gas("owner-3", |c| {
        c.claim();
    });
    f.next();
    let gas = [
        ("crank: a full sky placed, then 8 ticks", quiet),
        ("crank: 8 ticks, every satellite pushed in each", busy),
        ("crank: 1 tick of a full sky", steady),
        ("push", push),
        ("launch", launch),
        ("claim", claim),
    ];
    (f.sky(), gas)
}

#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_guest_flies_the_same_sky_within_its_gas() {
    let (native, _) = heaviest(Code::Native);
    let (guest, gas) = heaviest(Code::Rv32);
    for (call, spent) in gas {
        println!("{call}: {spent} gas");
    }
    assert_eq!(guest, native);
    let [
        (_, quiet),
        (_, busy),
        (_, steady),
        (_, push),
        (_, launch),
        (_, claim),
    ] = gas;
    assert!(quiet < 15_000_000, "quiet crank: {quiet}");
    assert!(busy < 40_000_000, "busy crank: {busy}");
    // Well within the default transaction gas limit of 10 million.
    assert!(steady < 3_000_000, "steady crank: {steady}");
    for (call, spent) in [("push", push), ("launch", launch), ("claim", claim)] {
        assert!(spent < 1_000_000, "{call}: {spent}");
    }
}
