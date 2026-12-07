# Microgrid: a power market that obeys Kirchhoff's laws

A neighbourhood grid where households trade power with each other. The operator
builds the grid from its buses and lines, registers each household's meter at
its bus, and opens trading for each delivery period, an hour say. Sellers offer
watts at a price. Buyers take them, and pay the seller for the energy and the
operator for the lines.

The catch is physics. Power does not follow the route a trade names. It spreads
over every route between the seller and the buyer, as Kirchhoff's laws require,
so a trade between two neighbours also puts power on lines across the grid,
lines that neither of them is on. Each line has a limit, and a market that
schedules more than a line can carry has scheduled a blackout. So the contract
works out, from the grid's shape, what share of every trade crosses each line,
and the runtime admits a block's trades only while every line stays within its
limit, both ways.

What makes this a Thruput example is that every trade touches every line it
loads, so on a chain that runs transactions one at a time, every trade on the
grid would wait for every other: each would read the lines' flows and write
them back. Here each line's limit is a pair of
[`CapacityConstraint`](src/implementation.rs)s, the room left on it each way. A
trade takes from the room the way its power goes on each line, and gives room
the other way. It never reads and rewrites a flow total. So a crowd of trades
lands in one block, and the runtime checks the sums.

Read [Counter](../counter/README.md) and [Waitlist](../waitlist/README.md)
first.

## Run

Complete the [setup](../../README.md#setup). From the repo root, without a node
or npm:

```sh
cargo test -p microgrid --locked
```

Expected: **21 tests pass**, and one RV32 test is ignored.

- The shift factors (7 tests): a triangle sends two thirds of a watt direct and
  a third round; parallel lines share in proportion to how well they conduct; a
  grid without loops has one route for every watt; a trade puts power on a line
  that touches neither end; and on the largest grid, every bus's flows add up,
  as Kirchhoff's current law says they must. Grids that are not one grid are
  refused.
- The market (14 tests): a trade pays for the energy and for every line it
  crosses. A line that neither end of a trade is on can stop it. Eighty buys
  from forty buyers land in one block. Twenty buys that would overload a line
  are trimmed to the twelve that fit. Power sent back across a full line makes
  room on it from the next block. A seller cannot be oversold, even by a
  withdrawal in the same block, in either order. A new price holds from the
  next block, and buyers set a limit. Trading closes when the period starts.
  Only the operator registers meters and opens periods, and only meters trade:
  neighbours on one bus pay nothing for the lines. Bad grids and terms are
  refused. On a 16-bus grid, six blocks of trades from every bus keep every
  line within its limit, and each line's flow is exactly the sum of the trades
  that landed. Buys store nothing, and closing a period returns what opening it
  stored.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, `thruput test -p microgrid` builds the contract and
runs the heaviest calls in the RV32 guest, on the largest grid. The guest must
compute exactly the shift factors and line flows the native build does.

## How power spreads

From [`flow.rs`](src/flow.rs). Four buses in a ring, every line alike: 0-1 is
line 0, 1-2 line 1, 2-3 line 2, and 3-0 line 3. A watt sent from bus 1 to its
neighbour, bus 2, takes both routes. The direct one conducts three times as
well as the long way round, so it carries three quarters:

| Line | Joins | Share of a watt from bus 1 to bus 2 |
| --- | --- | ---: |
| 0 | 0 → 1 | −¼ |
| 1 | 1 → 2 | +¾ |
| 2 | 2 → 3 | −¼ |
| 3 | 3 → 0 | −¼ |

A negative share flows against the line's direction. Line 3 joins buses 3 and
0, and still carries a quarter of the trade.

These shares are the grid's *shift factors*. In the DC power flow model that
grid operators schedule with, they depend only on the lines and how well each
conducts, and flows add up: a line carries the sum of what every trade puts on
it. `initialize` computes them once. It inverts the grid's susceptance matrix
by Gauss-Jordan elimination, in 64-bit fixed point, with every product going
through the runtime's exact 256-bit multiply-and-divide, and rounds the factors
to 32 bits. So nobody supplies the factors, and every node computes the same
ones.

## How a line keeps its limit

From [the first test](tests/test.rs). Every line takes 1,200 W. Alice, at bus
1, offers 2,000 W at 3 a watt-hour; Bob, at bus 2, buys 800 W for the hour.
Three quarters of it, 600 W, crosses line 1, and 200 W goes round:

| Line | Flow | Room forward | Room back |
| --- | ---: | ---: | ---: |
| 1, from 1 to 2 | +600 | 600 | 1,800 |
| 0, 2 and 3 | −200 | 1,400 | 1,000 |

Each line has a room for each direction, which starts at its limit. A trade
takes its flow from the room the way the flow goes, and adds it to the other:
600 W more could cross line 1 toward bus 2, and 1,800 W toward bus 1, since
that would first cancel Bob's 600 W. The rooms are in watts times 2^32, so the
runtime's sums are exact in the shift factors.

Trades in one block do not see each other. The contract checks each against the
rooms as of the block's start, which turns away a trade that could never fit
with a clear error, `LineFull`. Whether a block's trades fit *together* is the
runtime's check: it admits them while every room they take from stays at or
above zero, and turns away the rest.

What a trade adds to a room counts from the next block. In
`power_sent_back_across_a_full_line_makes_room_from_the_next_block`, line 1 is
full toward bus 2. Erin, at bus 1, buys 400 W from Dave, at bus 2: 300 W the
other way over line 1. It lands, and from the next block, Bob can buy 400 W
more from Alice over the same line. That is sound because every trade lasts
its whole period: Erin's counterflow is there for as long as Bob's trade is.

## What a trade costs

A trade of `watts` for a period pays:

- **the energy**, to the seller: the watt-hours times the seller's price;
- **the network charge**, to the operator: the watt-hours each line carries
  for the trade, added up over the lines, times the tariff. Bob's 800 W put
  1,200 W on the lines, so at a tariff of 1 he paid 1,200 for the hour.

Both round up, and both are paid in native tokens, on an allowance the buyer
grants the grid. A buy pays the price as of its block's start, and only if it
is at most the buyer's `max_price`. A seller's new price holds from the next
block, so no buy can be priced off another in its block.

Neighbours on one bus trade without using a line, and pay no network charge.

## Gas

From the RV32 test (`thruput test`, SDK 0.64.0, CLI 0.48.1), on the largest
grid: 16 buses and 32 lines, with a trade that puts power on all 32.

| Call | Gas |
| --- | ---: |
| `initialize`: shift factors for 16 buses and 32 lines | 1.29M |
| `open` a period: 64 rooms | 199k |
| `offer` | 134k |
| `buy` across all 32 lines | 1.72M |
| `close` a period | 160k |

Every call fits the default transaction gas limit of 10 million. A buy does a
constant amount of work for each line it loads, and a grid has at most 32.

## Why it holds up

| Concern | Design | Test |
| --- | --- | --- |
| Trades on one line conflicting | Rooms are `CapacityConstraint`s that trades only take from and give to | `a_crowd_buys_in_one_block_and_every_trade_lands` |
| A block overloading a line | The runtime admits a block's trades while every room stays at or above zero | `a_block_that_would_overload_a_line_is_trimmed_to_fit`, `across_a_large_grid_every_line_stays_within_its_limit` |
| Power taking routes the trade does not name | Shift factors from the grid's physics, computed on chain | `a_trade_can_fill_a_line_that_neither_end_is_on`; the flow tests |
| Counting on counterflow that stops | Every trade lasts its whole period; what a trade gives counts from the next block | `power_sent_back_across_a_full_line_makes_room_from_the_next_block` |
| Overselling a seller | A seller's watts are a `Balance`, which the runtime keeps at or above zero across a block | `a_seller_cannot_be_oversold`, `a_withdrawal_and_buys_take_from_the_same_watts` |
| A price changed under a buyer | Buys pay the price as of the block's start, up to `max_price` | `a_new_price_holds_from_the_next_block_and_buyers_set_their_limit` |
| Holding line room for free | Meters are registered by the operator, and every trade pays the network charge on every watt-hour it puts on a line | `a_trade_pays_for_the_energy_and_for_every_line_it_crosses` |
| Draining the grid through storage | Buys store nothing; only the operator's calls and offers do, and `close` and `clear` delete them once a period starts | `buys_store_nothing_and_closing_returns_what_opening_stored` |
| A period that can never be closed | `open` refuses a period whose start is past the end of time | `only_the_operator_registers_meters_and_opens_periods` |
| Heavy calls | At most 16 buses and 32 lines; a buy does a fixed amount for each line | RV32 test |
| Overflow in the elimination | Fixed point with exact 256-bit products, and bounds on every input | `the_largest_grid_fits_its_integers_and_conserves_power` |
| The guest computing different factors | Integer arithmetic only | The RV32 test compares the guest's factors and flows with the native ones |

What it does not protect against:

- **The operator is trusted.** It places meters, and the chain cannot see
  where a meter is wired. A meter registered at the wrong bus schedules flows
  that are not there. The operator also sets the limits and the tariff, and
  nobody can trade in a period it has not opened.
- **A schedule is not delivery.** The `Traded` events are what each meter
  should put in or take out. Settling against what the meters measured, and
  charging whoever fell short, is off chain.
- **The model is the DC approximation.** It ignores losses, reactive power and
  voltage, and the power flowing outside the market. Set each limit to what the
  line can give the market, with a margin.
- **No line trips.** When a real line fails, its flow moves to the others, and
  operators also keep the flows after any one failure within limits. Those
  limits are linear in the trades too, so the same design could keep them,
  with more rooms for each trade to write.
- **Line room is first come, first served.** The tariff is flat, so the last
  room on a congested line goes to whichever trades a block producer puts first,
  not to whoever values it most. Pricing congestion is an exercise below.
- **Two meters of one owner can trade with each other** to hold line room. It
  costs them the network charge on all of it, and they cannot hold more than a
  line's limit.

## Use it

Deploy the contract and call `initialize(terms)` in one transaction. Before or
during that transaction, send the contract native tokens for what it will
store: a value for each meter the operator registers, a room for each line in
each period it opens, and two values for each seller's offer in a period. The
caller is the operator. The terms give the number of buses, the lines (with
their buses, susceptance and limit in watts), the length of a period and when
period 0 starts, and the tariff.

The operator calls `register(meter, bus)` for each meter, and `open(period)`
before each period starts. Then, until the period starts:

- a seller calls `offer(period, price, watts)` to set its price, in native
  tokens a watt-hour, and add to the watts it has for sale, and
  `withdraw(period, watts)` to take some back;
- a buyer grants the grid a native-token allowance, and calls
  `buy(period, seller, watts, max_price)`, which returns what it cost.

Once the period starts, anyone may call `close(period)` and
`clear(seller, period)` to delete its rooms and offers.

`quote(period, seller, buyer, watts)` prices a trade before it is made.
`factors(from, to)` gives the share of a watt between two buses that crosses
each line, and `line(period, line)` the flow on a line and its room each way.
`grid()`, `shift(bus)`, `meter(meter)`, `offer_of(seller, period)` and
`is_open(period)` read the rest. Each registration, open, offer and trade emits
an event. The `Traded` events are the period's schedule.

## Read

1. [Flow](src/flow.rs): the shift factors, and the elimination that computes
   them.
2. [Implementation](src/implementation.rs): `buy`, and the loop over the lines
   that takes room one way and gives it the other.
3. [Flow tests](tests/flow.rs): the factors on small grids you can check by
   hand, and Kirchhoff's current law on the largest.
4. [Native tests](tests/test.rs): `env.transaction().build()` executes several
   transactions before any commits, which puts them in one block.
5. [RV32 test](tests/test_rv32.rs): the heaviest calls in the guest, and the
   gas each spends.

## Try a change

In `buy`, delete the line that gives room the other way,
`market.room.at_mut(relieved).consume_capacity(-flow.abs())`, and rerun. Seven
tests fail. A trade that pushes power against a full line no longer makes room
on it: in `power_sent_back_across_a_full_line_makes_room_from_the_next_block`,
Bob's second buy would be refused, though with Erin's trade the line carries
only 600 W. And a line's two rooms no longer add up to twice its limit, so the
flow that `line` reads from them is wrong from the first trade on.

Or in `buy`, delete the `ensure` that refuses a trade with `LineFull`. Four
tests fail, each because it expected that error, and the call went through. No
line goes over its limit: the runtime turns those transactions away when they
commit. In `across_a_large_grid_every_line_stays_within_its_limit`, every line
still keeps its limit and carries exactly the trades that landed; only the
contract no longer refuses any.

Or price the congestion. Give each line's room toward each end a
[`FeeMarket`](../waitlist/fee-market/src/lib.rs), steered by how full the room
was at the block's start, and charge a trade each loaded room's fee for the
watts it takes. A congested line then grows dearer block by block, as a
locational price would, and the last of its room goes to whoever pays for it.
