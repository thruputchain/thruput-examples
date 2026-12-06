//! The physics, in integers: a star at the origin, and satellites that fall toward it.
//!
//! Every node that runs a crank must reach the same sky, so nothing here uses floating point.
//! Positions are `i64` distances, velocities are distances per substep, and gravity is computed
//! with 128-bit integer arithmetic that rounds the same way on every machine. A client that wants
//! to show where a satellite is going runs these same functions; see [`advance`].
//!
//! The integrator is semi-implicit (symplectic) Euler: each substep pulls a satellite's velocity
//! toward the star, then moves it by its new velocity. Unlike plain Euler, it does not pump energy
//! into an orbit, so an orbit left alone stays an orbit. Rounding each component of the pull to
//! the nearest unit, symmetrically, keeps the pull pointing at the star: rounding both toward minus
//! infinity would twist every orbit a little the same way each substep, and over a few hundred
//! orbits that turns a circle into a long ellipse. The tests hold a circular orbit within a
//! percent of its radius for a hundred orbits.
//!
//! Every quantity has a bound, and the comments say why each product fits its integer. On a chain,
//! overflow wraps silently, so the bounds are the proof that it never happens.

use thruput_sdk::*;

/// Past this distance from the star, in each axis, a satellite has escaped and is lost.
pub const EDGE: i64 = 1 << 30;

/// The star's radius. A satellite closer than this has fallen in and is lost.
pub const STAR: i64 = 1 << 25;

/// Two satellites closer than this, centre to centre, have collided. Both are lost.
pub const COLLISION: i64 = 1 << 22;

/// The star's gravitational parameter, `G` times its mass, in distance³ per substep². A circular
/// orbit at a quarter of the edge (`2^28`) takes 1,024 substeps, which is 64 ticks.
pub const MU: u128 = 728_000_000_000_000_000_000;

/// How many substeps a tick is integrated in.
pub const SUBSTEPS: u32 = 16;

/// The most satellites in the sky at once.
pub const MAX_SATELLITES: usize = 32;

// Gravity is `MU * c / r^3` for each component `c`, computed as `k * |c| >> SHIFT` with
// `k = (MU << SHIFT) / r^3`. It all stays in 64 bits. The guest's registers are 32 bits wide, and
// 128-bit arithmetic, a 128-bit division above all, costs several times as much there. So `r^3`
// is computed shifted right by 50, and `MU << SHIFT` with it: `k = MU_SCALED / (r^3 >> 50)`.
const SHIFT: u32 = 36;
const MU_SCALED: u64 = (MU >> (50 - SHIFT)) as u64;

/// A satellite's position and velocity.
#[contract_type]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Body {
    pub x: i64,
    pub y: i64,
    pub vx: i64,
    pub vy: i64,
}

/// How a satellite was lost.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// It came within [`STAR`] of the star.
    Fell = 0,
    /// It went past [`EDGE`].
    Escaped = 1,
    /// It came within [`COLLISION`] of another satellite.
    Collided = 2,
}

/// The integer square root: the largest `r` with `r * r <= n`. Digit by digit, with no division,
/// so it costs the same few dozen steps on every machine.
pub fn isqrt(n: u64) -> u64 {
    let mut rest = n;
    let mut root = 0u64;
    let mut bit = 1u64 << 62;
    while bit > n {
        bit >>= 2;
    }
    while bit != 0 {
        if rest >= root + bit {
            rest -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root
}

/// The star's pull on a satellite at `(x, y)`, as a change in velocity over one substep.
///
/// Call it only inside the world: at least [`STAR`] from the star, and within [`EDGE`] in each
/// axis. [`advance`] removes every satellite that leaves it before pulling on it again.
pub fn gravity(x: i64, y: i64) -> (i64, i64) {
    // Inside the world, |x| and |y| are at most 2^30, so each square is at most 2^60, r^2 at most
    // 2^61, and r under 2^31. At least STAR from the star, r^2 is at least 2^50.
    let (ax, ay) = (x.unsigned_abs(), y.unsigned_abs());
    let r2 = ax * ax + ay * ay;
    let r = isqrt(r2);
    // r^3 >> 50, in two steps that each fit: r^2 >> 30 is at least 2^20, so it loses under one
    // part in 2^20, and at most 2^31; times r, it is under 2^62. The result is at least 2^25, and
    // MU_SCALED is under 2^56, so k is under 2^31.
    let r3 = ((r2 >> 30) * r) >> 20;
    let k = MU_SCALED / r3;
    // k * |c| is at most k * r, which is about (MU << SHIFT) / r^2: under 2^56.
    let pull = |c: i64| -> i64 {
        let magnitude = ((k * c.unsigned_abs() + (1 << (SHIFT - 1))) >> SHIFT) as i64;
        if c < 0 { magnitude } else { -magnitude }
    };
    (pull(x), pull(y))
}

/// Where a satellite stands relative to the world: inside it, or lost.
pub fn fate(body: &Body) -> Option<Fate> {
    if body.x.unsigned_abs() > EDGE as u64 || body.y.unsigned_abs() > EDGE as u64 {
        return Some(Fate::Escaped);
    }
    // Within the edge, each square is at most 2^60.
    let r2 = body.x as i128 * body.x as i128 + body.y as i128 * body.y as i128;
    if r2 < STAR as i128 * STAR as i128 {
        return Some(Fate::Fell);
    }
    None
}

/// Whether two satellites are close enough to have collided. Both must be inside the world, as
/// [`fate`] judges it, so that the differences of their positions fit.
pub fn collide(a: &Body, b: &Body) -> bool {
    let (dx, dy) = (a.x - b.x, a.y - b.y);
    // A cheap test first: most pairs are far apart in one axis.
    if dx.unsigned_abs() >= COLLISION as u64 || dy.unsigned_abs() >= COLLISION as u64 {
        return false;
    }
    dx * dx + dy * dy < COLLISION * COLLISION
}

/// One substep for one satellite: pull its velocity toward the star, then move it.
pub fn substep(body: &mut Body) {
    let (ax, ay) = gravity(body.x, body.y);
    body.vx += ax;
    body.vy += ay;
    body.x += body.vx;
    body.y += body.vy;
}

/// Integrate one tick: [`SUBSTEPS`] substeps of every satellite in `sky`, an empty slot being
/// `None`.
///
/// After each substep, a satellite that has fallen in or escaped is lost, and then every pair
/// still in the sky that has come together is lost too. Each loss empties its slot and is
/// reported to `lost`, with the slot, the substep, and how. The order is fixed, slot by slot, so
/// every machine loses the same satellites in the same order.
///
/// Every satellite in `sky` must start inside the world, as [`fate`] judges it. Its velocity
/// must be far below 2^62, so that a substep's move cannot overflow; the contract keeps it under
/// 2^26 (see `MAX_TICK_PUSH`).
pub fn advance(sky: &mut [Option<Body>; MAX_SATELLITES], mut lost: impl FnMut(usize, u32, Fate)) {
    for step in 0..SUBSTEPS {
        for (slot, entry) in sky.iter_mut().enumerate() {
            if let Some(body) = entry {
                substep(body);
                if let Some(how) = fate(body) {
                    *entry = None;
                    lost(slot, step, how);
                }
            }
        }
        // Mark every satellite in a collision before removing any, so that three that meet at
        // once are all lost.
        let mut hit = [false; MAX_SATELLITES];
        for i in 0..MAX_SATELLITES {
            let Some(a) = &sky[i] else { continue };
            for j in i + 1..MAX_SATELLITES {
                if let Some(b) = &sky[j]
                    && collide(a, b)
                {
                    hit[i] = true;
                    hit[j] = true;
                }
            }
        }
        for (slot, entry) in sky.iter_mut().enumerate() {
            if hit[slot] {
                *entry = None;
                lost(slot, step, Fate::Collided);
            }
        }
    }
}

/// The speed of a circular orbit at radius `r`, rounded down: a satellite at `(r, 0)` moving at
/// `(0, circular_speed(r))` goes round the star. For clients and tests choosing a launch.
pub fn circular_speed(r: i64) -> i64 {
    // MU / r is at most 2^45 for r at least 2^25 in the world, so it fits a u64.
    isqrt((MU / r as u128) as u64) as i64
}
