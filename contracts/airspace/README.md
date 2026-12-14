# Airspace: drone flight plans the runtime keeps apart

Delivery drones, survey drones and air taxis will share the sky over a city.
Before one takes off, its flight has to fit around every other: no two may be
in the same place at the same time. Today a central service checks each new
flight plan against the rest, one at a time. A chain could be that neutral
service, but on a chain that runs transactions one at a time, every booking
reads and rewrites the shared sky, so a block holds a handful of them.

Here the sky is a grid of cells, in layers, and time is a run of equal slots.
A flight plan starts in a cell and makes a move each slot: it holds its cell,
or flies to a neighbour. Each cell has room for some number of flights in each
slot. A booking takes a unit of room from each cell and slot it holds, or lands
nowhere. Bookings in different parts of the sky, or at different times, never
touch, and when more flights race for one spot than it has room for, the
runtime admits as many as fit and turns the rest away whole.

What makes it a Thruput example:

- **The runtime keeps the sky's capacity across a block.** Each cell's room in
  each slot is a `CapacityConstraint`. A booking only takes from rooms: it reads
  nothing another booking writes. Forty drones on their own lanes all book in
  one block, in either order. Ten that race for one corridor with room for three
  find three admitted and seven turned away, with nothing held and nothing paid.
- **Storage that stays bounded.** Each cell has one room for each slot a
  booking can reach, used again once its slot has passed. The first booking to
  reach a room for a new slot resets it, and every booking in that block that
  finds it so writes the same two values, which merge.
- **A geometric guarantee, checked by the contract.** A flight holds the cell it
  is in and the cell it is flying to, so two flights that hold no cell and slot
  in common are always at least a cell apart. With room for one in each cell,
  that is separation between every pair of drones.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/sky.rs`](src/sky.rs) | Cells, moves, zones, and the spots a plan holds. Pure, and usable off chain. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: rooms, booking, cancelling, clearing, and the views. |
| [`tests/common/mod.rs`](tests/common/mod.rs) | The fixture, and what a client does off chain: writes plans, and routes around booked flights. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p airspace --locked
```

Expected: **26 tests pass**, and 1 RV32 test is ignored.

[`tests/sky.rs`](tests/sky.rs) (5) checks the geometry. A plan holds where it
is and where it flies to, stays inside the sky and out of its zones. A swap in
mid-air shares spots. Of 2,000 random plans in a crowded sky, those kept as a
sky with room for one would keep them are a cell apart at every eighth of every
slot, and many pass at exactly a cell.

[`tests/test.rs`](tests/test.rs) (21) runs the contract. A flight pays for the
spots it holds, departs after the lead and lands within the horizon, and stays
out of zones. A full spot takes no more flights. A crowd books in one block; a
race for one corridor is packed to its room; two drones that meet are the only
ones a block turns away; drones cannot swap cells; a follower keeps a cell
back. A cancellation frees the sky from the next block, and two cancellations
in one block give the room back once. A room is reused a ring later. A client
routes around booked flights with a search off chain, and the sky admits its
route. Callers pay for what they store, with no float, and a landed flight's
record is cleared for the bounty its booking left.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p airspace
thruput test -p airspace
```

It runs, in the RV32 guest, on the largest sky (64 × 64 cells, 8 layers) with a
plan of 64 moves that changes cell in every slot, the most spots a plan holds.
Storage is priced, so the costs include charging the item fees and paying the
bounty:

| Run | Gas |
| --- | ---: |
| Book the 64-move plan, through rooms nobody has used | 5.43M |
| Book it again, through rooms in use | 10.2M |
| Book it a ring later, resetting every room | 5.44M |
| Quote it | 5.09M |
| Cancel it | 0.35M |
| Book a plan of one move | 0.36M |
| Clear a landed flight, paying its bounty | 0.13M |

Nearly all of a booking is reading stored rooms: about 39 thousand gas a read,
where a write costs a few thousand. A room that is new, or set for a slot that
has passed, needs one read; a room in use needs a second, to refuse a full
spot with a clear error. No call's stack goes past 7 KiB of the guest's 30. The
contract's code is 43 KiB, under the chain's 64 KiB cap.

## The sky

A sky is `width` by `depth` cells, in `layers`: `x` east, `y` north, `z` up. Its
terms fix how long a slot lasts, so a slot and a cell's size set how fast
drones fly. Up to 8 zones close boxes of cells: a stadium, an airport's
approach.

A plan is a start cell, a departure slot, and up to 64 moves: hold, east, west,
north, south, up or down. There are no diagonal moves: a drone flying
diagonally passes the corner four cells share, as close to drones in the other
two cells as to one in its own.

A plan holds **spots**, a cell for a slot each:

```
slot 5:  (0,0) → (1,0)    holds (0,0) and (1,0)
slot 6:  (1,0) holds      holds (1,0)
slot 7:  (1,0) → (1,1)    holds (1,0) and (1,1)
slot 8:  arrives at (1,1) holds (1,1)
```

In each slot, a flight holds the cell it is in when the slot begins and the
cell it is flying to. So a drone that would fly into a cell in the slot another
leaves it needs a spot the other holds, and so does a swap in mid-air: two
drones each flying into the other's cell, who would meet halfway.

**Why two flights that share no spot are a cell apart.** In a slot, a flight is
on the segment between the centres of its cells there. Take a point on each of
two such segments, less than a cell apart on every axis. Each point is at a
centre's coordinate on every axis but the one its segment runs along. Take the
second point's coordinate along the first segment's axis, and the first's along
the second's: that is a centre on both segments, a cell both flights hold. Two
segments along one line whose cells differ have a cell between them.
[`tests/sky.rs`](tests/sky.rs) checks it on thousands of pairs.

## Booking

`book(plan)` checks the plan against the clock and the sky:

| Check | Why |
| --- | --- |
| It departs at least `lead` slots after this block's | No booking holds the slot drones are already in. |
| It arrives at most `horizon` slots after this block's | The rooms form a ring of `horizon + 1` slots. |
| Every cell is inside the sky, and out of its zones | |
| Every spot in use had room as the block began | A clear error, before the runtime's check at commit. |
| The operator has not booked this plan already | The flight's id is the plan's. |

Then it takes a unit of room from each spot, records the flight, and charges:
`price` for each spot, in the currency, to the treasury; and in native tokens,
the item fee for the flight, for each room it is the first to use, and one more
as a bounty for clearing the flight's record. `quote(plan)` says what a booking
would hold and pay, and whether it fits, as of the block's start.

`cancel(id)` is for the operator, before the flight departs. It gives its rooms
back from the next block. The price is not paid back. `clear(id)` is for anyone,
once the flight has landed: it deletes the record and pays the caller the
bounty.

## The ring

A room is a cell's capacity for one slot. Slot `s` uses room `s` modulo
`horizon + 1` of its cell. A booking only writes slots from `lead` to `horizon`
ahead, so any two it can write are less than a ring apart, and slot `s +
horizon + 1` comes in reach only once slot `s` has passed. Then nobody can book
or cancel anything in slot `s`, and its room is free for the slot a ring on.

Each room holds the slot it is set for, and its free units. A booking that finds
a room set for another slot, or not there at all, sets it for its own slot with
the full capacity before taking a unit. Every booking in the block that finds
it so sets the same values, and identical sets merge, so no crank or clean-up is
ever needed. A sky never stores more than its cells times `horizon + 1` rooms.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Bookings conflicting | A booking only takes from `CapacityConstraint`s: it writes nothing another reads. Rooms are per cell and slot, so bookings elsewhere never meet. | `a_crowd_books_across_the_sky_in_one_block` |
| Overbooking a spot | The runtime keeps each room at or above zero across the block, and admits a booking whole or not at all. | `a_block_that_races_for_one_corridor_is_packed_to_its_room`, `a_block_turns_away_only_the_flights_that_meet` |
| Collisions in transit | A flight holds the cell it flies to as well as the one it leaves. | `drones_cannot_swap_cells_in_mid_air`, `a_follower_keeps_a_cell_between_it_and_the_leader`, `tests/sky.rs` |
| Hoarding the sky | Every spot costs `price`, which is not paid back on cancelling; a booking reaches at most `horizon` slots ahead. Holding a corridor for an hour costs an hour of its spots. | `a_cancellation_frees_the_sky_from_the_next_block` |
| Giving room back twice | The flight's deletion is exclusive: of two cancellations in one block, one lands. | `of_two_cancellations_of_one_flight_in_one_block_one_lands` |
| Taking room twice | The flight is written exclusively: of two identical bookings in one block, one lands. | `a_booking_sent_twice_in_one_block_books_once` |
| Recycled rooms read wrongly | A room serves another slot only after its slot has passed, when nothing can book or cancel in it. The reset is two identical writes. | `a_room_is_reused_once_its_slot_has_passed` |
| Storage griefing | A booking pays the item fee for each item it stores, in its own transaction, so the sky needs no float. Rooms are bounded by the ring. | `callers_pay_for_what_they_store`, `a_block_of_bookings_brings_its_own_fees`, `the_largest_item_fits_the_fee` |
| Records that pile up | A booking leaves a bounty, an item fee, for whoever clears its record once it lands. The record's storage only comes back to the sky as the block ends, too late to pay from, so the booking pays in advance. Of two clearings in one block, one is paid. | `a_landed_flight_is_cleared_for_its_bounty` |
| Heavy calls | At most 64 moves, so at most 129 spots. The caller pays the gas: `BOOK_GAS` is about twice the costliest measured. Nothing loops over other flights. | RV32 test |

What it does not protect against:

- The sky's keeper is trusted: it chooses the terms, and the treasury flies
  free, since its price is paid to itself.
- A booking is first come, first served. A pending booking can be copied and
  front-run by anyone willing to pay for the spots, and a block producer chooses
  which of a block's racing bookings land.
- The clock is the block producer's: slots follow block time.
- A booking is a promise about where a drone will be, not a check on where it
  is. Drones that leave their plan, and aircraft that never booked, are a matter
  for tactical detect-and-avoid and for enforcement off chain.
- Above a capacity of 1, two flights may hold one cell, and keep apart inside it
  by themselves.
- Nothing pays an operator to cancel. A grounded drone's spots stay held unless
  its operator gives them back.
- The currency is trusted, as in any payment.

## Try a change

1. In `Sky::held`, drop the spot a flight flies to: change `if next != at` to
   `if false`. Run `cargo test -p airspace swap`: two drones now swap cells in
   mid-air, and both are admitted.
2. In `cancel`, delete the flight with `delete()` instead of
   `delete_exclusive()`. Run `cargo test -p airspace cancellations`: two
   cancellations in one block both land, and give the flight's room back twice,
   so two flights now fit where one should.
3. In `a_client_routes_around_booked_flights`, give the sky room for 2 in each
   cell. Run `cargo test -p airspace routes`: the route is now the straight
   line's nine moves, through the wall, each of its cells shared by a hovering
   drone and the courier.
