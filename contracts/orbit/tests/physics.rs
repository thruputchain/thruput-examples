//! The physics on its own, with no contract: orbits that stay orbits, satellites that fall,
//! escape and collide, and the symmetry that keeps rounding from twisting an orbit.

use orbit::physics::*;

// Where a satellite is, as a distance from the star.
fn radius(body: &Body) -> f64 {
    (body.x as f64).hypot(body.y as f64)
}

// A satellite at `(r, 0)` on a circular orbit.
fn circular(r: i64) -> Body {
    Body {
        x: r,
        y: 0,
        vx: 0,
        vy: circular_speed(r),
    }
}

// Run `ticks` ticks of a sky with one satellite in it, and return the satellite, the smallest and
// largest radius it reached, and how it was lost, if it was.
fn fly(body: Body, ticks: u32) -> (Option<Body>, f64, f64, Option<Fate>) {
    let mut sky = [None; MAX_SATELLITES];
    sky[0] = Some(body);
    let (mut low, mut high) = (f64::MAX, 0f64);
    let mut fate = None;
    for _ in 0..ticks {
        advance(&mut sky, |_, _, how| fate = Some(how));
        let Some(body) = &sky[0] else { break };
        low = low.min(radius(body));
        high = high.max(radius(body));
    }
    (sky[0], low, high, fate)
}

#[test]
fn isqrt_is_the_floor_of_the_square_root() {
    let mut cases: Vec<u64> = vec![0, 1, 2, 3, 4, 15, 16, 17, u64::MAX, 1 << 62, (1 << 62) - 1];
    for r in [1u64, 2, 1 << 20, (1 << 31) + 7, (1 << 32) - 1] {
        cases.extend([r * r - 1, r * r, r * r + 1]);
    }
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..100_000 {
        // A xorshift, for inputs of every size.
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        cases.push(x >> (x % 64));
    }
    for n in cases {
        let r = isqrt(n) as u128;
        assert!(
            r * r <= n as u128 && (r + 1) * (r + 1) > n as u128,
            "isqrt({n}) = {r}"
        );
    }
}

// Gravity points at the star exactly as often as it misses to either side: turning the
// satellite's position a quarter turn, or a half, turns the pull with it, to the unit. Rounding
// toward minus infinity instead would fail this, and twist every orbit the same way.
#[test]
fn gravity_turns_with_the_satellite() {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..10_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let px = (x % (1 << 30)) as i64 - (1 << 29);
        let py = ((x >> 32) % (1 << 30)) as i64 - (1 << 29);
        if px.abs().max(py.abs()) < STAR {
            continue;
        }
        let (ax, ay) = gravity(px, py);
        assert_eq!(gravity(-py, px), (-ay, ax));
        assert_eq!(gravity(-px, -py), (-ax, -ay));
        assert_eq!(gravity(py, px), (ay, ax));
    }
}

// The pull is largest at the star's surface and smallest at the corners of the world, and
// nothing in between overflows: these tests run with overflow checks on.
#[test]
fn gravity_fits_its_integers_across_the_world() {
    let (near, _) = gravity(STAR, 0);
    let (far, _) = gravity(EDGE, EDGE);
    // MU / STAR^2, to within the rounding of k.
    let surface = (MU / (STAR as u128 * STAR as u128)) as i64;
    assert!((near + surface).abs() <= 1, "{near} against {surface}");
    assert!(far < 0 && -far < 512, "{far}");
    for (x, y) in [
        (STAR, 0),
        (0, -STAR),
        (EDGE, EDGE),
        (-EDGE, EDGE),
        (EDGE, 1),
        (STAR, STAR),
    ] {
        let (ax, ay) = gravity(x, y);
        assert!(ax.abs() < 1 << 20 && ay.abs() < 1 << 20);
    }
}

// A satellite past the edge has escaped, however far past: even at the most negative position,
// whose absolute value does not fit an `i64`.
#[test]
fn a_satellite_past_the_edge_has_escaped() {
    for (x, y) in [
        (EDGE + 1, 0),
        (0, -EDGE - 1),
        (i64::MIN, 0),
        (0, i64::MIN),
        (i64::MAX, 0),
    ] {
        let body = Body { x, y, vx: 0, vy: 0 };
        assert_eq!(fate(&body), Some(Fate::Escaped), "({x}, {y})");
    }
    assert_eq!(fate(&circular(EDGE)), None);
    assert_eq!(fate(&circular(STAR - 1)), Some(Fate::Fell));
}

// A circular orbit at a quarter of the edge takes 64 ticks. Left alone for a hundred orbits, it
// stays within a percent of its radius.
#[test]
fn a_circular_orbit_stays_circular() {
    let r = 1i64 << 28;
    let (end, low, high, fate) = fly(circular(r), 64 * 100);
    assert_eq!(fate, None);
    assert!(end.is_some());
    let r = r as f64;
    assert!(low > 0.99 * r && high < 1.01 * r, "{low} .. {high}");
}

// Orbits across the launch ring stay in the sky too, circular or within a tenth of circular speed.
// (Slower than that, an orbit from the inner edge dips into the star; faster, one from the outer
// edge swings past the edge of the world.)
#[test]
fn orbits_across_the_launch_ring_stay_up() {
    for r in [(1i64 << 26) + 1, 1 << 27, 3 << 27, 1 << 29] {
        for percent in [90, 100, 110] {
            let mut body = circular(r);
            body.vy = body.vy * percent / 100;
            let (end, low, high, fate) = fly(body, 2_000);
            assert_eq!(fate, None, "r {r}, {percent}%");
            assert!(end.is_some());
            assert!(low > STAR as f64 && high < EDGE as f64);
        }
    }
}

// A satellite let go at rest falls straight in.
#[test]
fn a_satellite_at_rest_falls_into_the_star() {
    let body = Body {
        x: 1 << 28,
        y: 0,
        vx: 0,
        vy: 0,
    };
    let (end, _, _, fate) = fly(body, 100);
    assert_eq!(fate, Some(Fate::Fell));
    assert_eq!(end, None);
}

// Half again as fast as a circular orbit is faster than escape speed, which is the square root
// of two times as fast.
#[test]
fn a_fast_satellite_escapes() {
    let mut body = circular(1 << 28);
    body.vy = body.vy * 3 / 2;
    let (end, _, _, fate) = fly(body, 1_000);
    assert_eq!(fate, Some(Fate::Escaped));
    assert_eq!(end, None);
}

// Two satellites on one circle, starting on opposite sides and going opposite ways, are mirror
// images of each other. They meet at the top of the circle, and both are lost in one substep.
#[test]
fn satellites_that_meet_collide() {
    let r = 1i64 << 28;
    let mut sky = [None; MAX_SATELLITES];
    sky[3] = Some(circular(r));
    sky[7] = Some(Body {
        x: -r,
        ..circular(r)
    });
    let mut losses = vec![];
    for tick in 0..32 {
        advance(&mut sky, |slot, step, fate| {
            losses.push((tick, slot, step, fate))
        });
        if !losses.is_empty() {
            break;
        }
        // Mirror images to the unit: gravity is symmetric under x -> -x.
        let (a, b) = (sky[3].unwrap(), sky[7].unwrap());
        assert_eq!((a.x, a.y, a.vx, a.vy), (-b.x, b.y, -b.vx, b.vy));
    }
    // A quarter of a 64-tick orbit.
    let (tick, _, step, _) = losses[0];
    assert!((15..=16).contains(&tick), "{losses:?}");
    assert_eq!(losses.iter().map(|l| l.1).collect::<Vec<_>>(), vec![3, 7]);
    assert!(
        losses
            .iter()
            .all(|l| (l.0, l.2, l.3) == (tick, step, Fate::Collided))
    );
    assert_eq!(sky.iter().flatten().count(), 0);
}

// A satellite far from every other is never lost to a collision, and the sky's other slots do
// not change how it moves.
#[test]
fn satellites_apart_move_independently() {
    let mut alone = [None; MAX_SATELLITES];
    alone[0] = Some(circular(1 << 28));
    let mut crowded = alone;
    crowded[1] = Some(circular(1 << 27));
    crowded[31] = Some(Body {
        x: -(1 << 29),
        ..circular(1 << 29)
    });
    for _ in 0..64 {
        advance(&mut alone, |_, _, _| panic!("lost"));
        advance(&mut crowded, |_, _, _| panic!("lost"));
    }
    assert_eq!(alone[0], crowded[0]);
}
