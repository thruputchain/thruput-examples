# Orbit: a shared sky the chain simulates

A star, and up to 32 satellites falling around it. Anyone can launch a
satellite, for a fee. Anyone can push any satellite, for a price per unit of
push. Anyone can crank the sky forward, and the contract integrates the physics
itself, tick by tick, in integers. A satellite is lost when it falls into the
star, flies off the edge, or hits another satellite. Each tick, the satellites
still up share a slice of the pot that launches and pushes paid into.

What makes this a Thruput example is the crowd. On a chain that runs
transactions one at a time, a shared world is a race: every action reads the
world and writes it back, so a block holds one action per object, and the rest
wait or fail. Here, a push is an addition to a cell for the tick it lands in,
and a launch is an insertion into a queue. Neither reads anything another
player writes in its block. So any number of players can push one satellite in
one block, and as many can launch as there are free seats, and all of them
commit. The crank is the one
writer of the sky. It reads only cells and queue entries for ticks that no
longer take any, so players never conflict with it either.

Read [Counter](../counter/README.md) and [Waitlist](../waitlist/README.md)
first.

## Run

Complete the [setup](../../README.md#setup). From the repo root, without a node
or npm:

```sh
cargo test -p orbit --locked
```

Expected: **27 tests pass**, and one RV32 test is ignored. The physics keeps a
circular orbit within a percent of its radius for a hundred orbits, and drops,
throws out and collides satellites as it should. In the contract, a launch is
placed in the next tick, and the sky is exactly what the physics computes.
Forty players push one satellite in one block, in either order, and all forty
commit; their pushes add up. Forty launches in one block find 32 seats, and the
runtime admits 32. A crank commits alongside launches and pushes in its block,
and of two cranks in one block, one commits. Survivors share each tick's payout
and the crank keeps an eighth. Under the network's storage prices, every call
pays for what it stores. Expected exceptions can appear in the output; the final
result is what determines success.

With the CLI installed, `thruput test -p orbit` builds the contract and runs
the heaviest calls in the RV32 guest. The guest must reach exactly the sky the
native build reaches.

## The sky

From [`physics.rs`](src/physics.rs). Distances are integers; velocities are
distances per substep.

| | |
| --- | --- |
| The star | At the origin, radius 2^25 |
| The edge | 2^30 from the star along either axis |
| A collision | Two satellites within 2^22 of each other |
| A launch | Starts 2^26 to 2^29 from the star, moving at most 2^23 a substep along each axis |
| A tick | 16 substeps. A circular orbit at 2^28 takes 64 ticks |

The integrator is semi-implicit Euler: each substep pulls a satellite's velocity
toward the star, then moves it. That keeps an orbit's energy from drifting. The
pull is rounded to the nearest unit, the same way in every direction, so it
points at the star as often as it misses to either side. Rounded toward minus
infinity instead, it twists every orbit the same way, a little each substep:
in a hundred orbits, a circle's radius wanders by over 6%. (See the last
change under [Try a change](#try-a-change).)

Everything fits 64 bits, and the comments in `gravity` say why each product
does. On a chain, overflow wraps silently, so those bounds are what make the
physics safe. They also make it cheap: in the guest, 128-bit arithmetic costs
several times as much.

A client draws where a satellite is going by running the same functions:
`orbit::physics::advance` integrates one tick of a sky.

## How a push merges

A push lands at the start of the next tick, as a change in the satellite's
velocity. Each satellite slot keeps eight cells per axis, one for each of the
next eight ticks. A cell is one stored integer: a label in the high bits, for
the tick and the satellite's id, and the sum of the pushes in the low bits.
See [`cell.rs`](src/cell.rs).

A push reads its cell. If the label is its own tick and satellite, it adds to
the cell. If not, the cell holds pushes for an earlier tick, already
integrated, or for a satellite since lost. So the push sets the cell to an empty
one with its own label, and then adds. Every push in that block reads the same
old label and sets the same value, and the runtime lets identical sets of one
key commit together. The additions merge on top. A block of pushes on one
satellite commits whole, whether the cell was ready for it or not.

A tick's pushes add up before they act, so the order of pushes in a tick cannot
matter. An attacker's push and a defender's opposite push in one tick cancel.

## How a launch waits its turn

A launch goes into a queue (`RCQ`), labelled with the tick after the one it was
sent in. Inserts into a queue never conflict. In that tick, the crank places
each launch for it, in queue order, in the lowest free slot.

A launch also takes a seat. The seats are a `CapacityConstraint` that starts at
32: a launch takes one, and a loss gives one back. A launch does not check the
count; the runtime checks the merged total when it packs a block, and leaves out
any launch that would take it below zero. So every launch in the queue has a
slot waiting when its tick comes, and the queue can never be longer than the
sky has room for. Forty launches in one block find 32 seats: 32 commit, and
eight are left out with nothing written. Their senders can send them again once
a satellite is lost.

## How the crank stays out of the way

A crank integrates the ticks the clock has reached, up to eight of them. For
each tick, it places the launches due, applies the pushes, moves every
satellite through 16 substeps, removes what was lost, and pays out.

The crank never conflicts with a player:

- **It reads only the past.** In tick `t`, a push writes the cells for tick
  `t + 1`. A crank in that block integrates no later than tick `t`. A push that
  would land more than eight ticks past the integrated world is refused with
  `Behind`, so it can never start over a cell the crank has yet to read. Any
  crank lets it in again.
- **It reads the queue up to its own tick.** A launch sent in tick `t` is for
  tick `t + 1`. The crank stops at the first queued launch for a later tick
  than it is integrating, so a launch in the crank's own block waits.
- **It locks only the world.** The crank writes `World` exclusively. Two cranks
  in one block would integrate the same ticks and pay the same payouts twice;
  with the lock, the runtime admits one and leaves out the other.

A crank with nothing owed writes nothing. A crank owed ticks in an empty sky
skips straight to the next launch due, or to the clock.

## Fees and payouts

- A **launch** pays the launch fee into the pot, plus `Prices::launch` toward
  the storage it may need: a queue item, its entry, and the integer that holds
  its owner's earnings.
- A **push** pays `push_price` for each unit along each axis, into the pot. A
  unit is 1,024 in velocity, about 1/1,600 of circular speed at 2^28. A push is
  at most 1,024 units along each axis.
- Each **tick** pays 1/1,024 of the pot, if any satellite is up. The crank keeps
  an eighth of it, paid at once, and the satellites up share the rest equally.
  An owner of two satellites gets two shares. Owners `claim` what they have
  earned.

The pot a crank pays from is the pot as of its block's start, so launches and
pushes in its block merge with its payout. Every payout is rounded down, and
the remainder stays in the pot.

## Gas

From the RV32 test (`thruput test`, SDK 0.64.0, CLI 0.48.1), with a full sky
whose 32 satellites each have their own owner, the most a crank pays:

| Call | Gas |
| --- | ---: |
| Crank: 1 tick of a full sky | 1.78M |
| Crank: a full sky placed, then 8 ticks | 11.0M |
| Crank: 8 ticks of a full sky, every satellite pushed in each | 30.7M |
| Push | 336k |
| Launch | 126k |
| Claim | 85k |

A crank in every tick fits the default transaction gas limit of 10 million
easily. A crank owed eight ticks needs a higher limit; a client should simulate
it first. Each stored item a crank reads costs about as much as a satellite's
physics for a tick. So satellites are stored eight to an item, and the crank
reads a tick's push cells only if a per-tick count says some push lands in it.

## Why it holds up

| Concern | Design | Test |
| --- | --- | --- |
| Pushes on one satellite colliding | Pushes add to a labelled cell; identical sets start it over | `a_crowd_pushes_one_satellite_in_one_block_and_the_pushes_add_up` |
| Order within a tick mattering | A tick's pushes sum before they act | `opposite_pushes_in_one_tick_cancel` |
| A push hitting a later satellite in the same slot | The cell's label names the satellite's id | `a_push_follows_its_satellite_and_not_its_slot` |
| A push overwriting pushes not yet integrated | A push more than eight ticks ahead of the world is refused | `a_world_left_behind_takes_no_pushes_until_cranked` |
| Flooding the queue | Seats bound the queue; a launch past them is left out of its block | `a_full_sky_turns_away_launches_when_the_block_is_packed` |
| A launch with nowhere to go | Every queued launch holds a seat | the same |
| Cranks paying twice | The crank locks `World` | `of_two_cranks_in_one_block_one_commits` |
| A crank blocking players | It reads only the cells of closed ticks, and a queue's consumer never conflicts with its inserts | `a_crank_commits_alongside_launches_and_pushes` |
| Heavy cranks | At most 8 ticks of at most 32 satellites; empty ticks skipped | RV32 test; `an_empty_sky_is_skipped_and_a_busy_one_is_cranked_8_ticks_at_a_time` |
| Players draining the world through storage | Every call pays for what it adds, at the network's prices; pushes add nothing | `callers_pay_for_what_they_store`, `a_world_costs_what_its_prices_say_to_start`, `stored_values_fit_their_fees` |
| Overflow in the physics | Every product is bounded, and a tick's pushes are clamped | `gravity_fits_its_integers_across_the_world` |
| The guest computing a different sky | Integer arithmetic only | RV32 test compares the guest's sky with the native one |

What it does not protect against:

- **Money is force.** Whoever pays for more push moves a satellite. A push is
  visible, as a `Pushed` event and in `pending`, for the rest of the tick
  before it lands, so a defender can answer it in the same tick.
- **Kamikaze launches.** A launch can be aimed at another satellite's path. Both
  are lost, and the attacker pays a launch fee for it.
- **Block producers set the clock.** A block's timepoint decides its tick, and a
  producer chooses which pushes and launches go in a block. So a producer
  decides which tick a push sent near a tick's end lands in.
- **A late crank spreads fees differently.** Fees paid while the world was
  behind count from the crank's first tick, not from the tick they were paid
  in. The difference is small, and nobody can steer it to one satellite.
- **Fast passes can miss.** Collisions are checked after each substep, so two
  satellites closing faster than 2^22 a substep can fly through each other.
  Two on circular orbits in opposite directions close that fast when they are
  within about 2.5 × 2^26 of the star.
- **Overpaid storage stays.** A launch pays a little more toward storage than it
  usually needs. The rest stays with the world, and nobody can withdraw it.
- **Ids run out.** A world places at most 2^32 - 1 satellites. That is more
  than four years of a full sky's worth a tick, at one-second ticks. After
  that, launches wait in the queue for good.

## Use it

Deploy the contract and call `initialize(terms)` in one transaction. Before or
during that transaction, send the contract native tokens for its deployment and
for `Prices::world`. The terms set the tick length (at least a second), the
launch fee, the push price, and the network's storage prices, which you read
from the RPC's storage costs (`baseDataItemCost`, `bytestringCostPerByte` and
`rcqCostPerEntry`).

A player grants the world a native-token allowance, then calls:

- `launch(body)`, which returns the tick the satellite is placed in;
- `push(slot, id, dx, dy)`, in push units, which returns the tick it lands in;
- `crank()`, which returns the tick the world has reached;
- `claim()`, which pays out what the caller's satellites have earned.

`world()`, `now_tick()`, `satellite(slot)`, `sky(flight)`, `pending(slot, tick)`,
`pot()`, `seats()` and `earnings(owner)` read the state. `sky(0)` and `sky(2)`
list every satellite up. Each launch, placement, push, loss, crank and claim
emits an event, for a client that draws the sky as it changes.

## Read

1. [Physics](src/physics.rs): `gravity` and its bounds, and `advance`, which
   integrates one tick and reports each loss.
2. [Cell](src/cell.rs): the labelled integer a push adds to.
3. [Implementation](src/implementation.rs): `push` and `launch`, then `crank`.
4. [Physics tests](tests/physics.rs): orbits that stay orbits, and why the
   rounding has to be symmetric.
5. [Native tests](tests/test.rs): `env.transaction().build()` executes several
   transactions before any commits, which puts them in one block.
6. [RV32 test](tests/test_rv32.rs): the heaviest cranks in the guest, and the
   gas each call spends.

## Try a change

In `crank`, write the world with `self.world.set(&world)` instead of
`set_exclusive`, then rerun. `of_two_cranks_in_one_block_one_commits` fails.
The two cranks compute the same sky and write the same values, and identical
sets do not conflict, so both commit: the tick is paid out twice, and both
crankers are paid.

Or in `add_push`, use `cells.at_mut_exclusive(axis)` instead of `at_mut`, as if
to stop two players from starting a cell over at once.
`a_crowd_pushes_one_satellite_in_one_block_and_the_pushes_add_up` fails. The
first push on a satellite in a block takes its cell's lock, and every other push
on it in that block is left out, as it would be on a chain that runs
transactions one at a time.

Or in `gravity`, compute the pull as `-((k as i128 * c as i128) >> SHIFT) as i64`,
which rounds toward minus infinity. Three physics tests fail: the pull no longer
turns with the satellite, two mirror-image orbits stop being mirror images, and
a circular orbit's radius wanders by over 6% in a hundred orbits.
