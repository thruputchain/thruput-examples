# Drip: a pool that sells big orders a sliver every second, for any number of traders at once

Sell 10 million of a token in one swap and you move the price against yourself, and
announce it to everyone who trades against you. Split it into a thousand swaps over a
day and you pay a thousand fees and someone has to send them all. Drip is a
**time-weighted AMM** (TWAMM, Paradigm, 2021): you place one order to "sell 10 million
over the next six hours", and the pool sells it a sliver every second against a
constant-product curve. Orders the other way meet yours at the pool's price, so only
the difference between the two flows moves it. Nobody runs a keeper: the next call to
the pool, whoever makes it, fills everything since the last call in closed form.

TWAMMs are hard to run on most chains. Every order has to be brought up to date
before anyone touches the pool, so the pool is one hot spot that every trader writes
to, and catching it up costs a loop over every interval that passed, each step full
of 256-bit arithmetic. Here neither is a problem:

- **The pool's clock is written by everyone at once.** Every call first brings the
  pool up to its block's time. All of a block's transactions start from the same
  snapshot, so they compute the same reserves, rates and earnings, and write the same
  values: identical writes do not conflict. On top of that, each adds its own change.
  The reserves and rates are mergeable integers (`NNInt`). The catch-up `set`s them to
  the caught-up value, and the call then `inc`s them by its own change. The runtime
  merges adds onto an equal set. So 64 traders place orders in one block while others
  withdraw, cancel, deposit and swap, and committed in either order the pool comes out
  the same.
- **A month in one call.** A stretch of any length is a closed form: three square
  roots and an exponential, kept to 64 significant bits, with the runtime's 256-bit
  multiply-divide and square root. Orders end only at boundaries, multiples of an
  interval the pool sets, and no order runs more than 64 intervals. So a catch-up
  visits at most 65 boundaries, however long the pool sat idle. In the guest, the
  worst case, 64 orders ending at 64 boundaries a year back, costs 7.8 million gas,
  under 1% of a transaction's default budget.
- **Locks only where a merge would be wrong.** A swap prices against the reserves its
  block started with, so a block takes one swap: one is all arbitrage needs. An order's
  record and the first deposit take exclusive locks. Nothing else does, and nothing but
  another swap can take a swap's block.

Read [Counter](../counter/README.md) and [Waitlist](../waitlist/README.md) first.

## Run

From the repository root, after [setup](../../README.md#setup), without a node or
npm:

```sh
cargo test -p drip --locked
```

Expected: **31 tests pass** (9 in `tests/curve.rs`, 22 in `tests/test.rs`), in about
40 seconds, and 1 RV32 test is ignored. Expected exceptions can appear in the output;
the final result is what determines success.

With the CLI installed, after `thruput build -p erc20 -- -F metadata`,
`thruput test -p drip --show-output` builds the contract and runs a scenario in the
RV32 guest. It checks that the guest comes out exactly as the native build does, and
prints what each call costs.

## Read in this order

| File | What it shows |
| --- | --- |
| [`src/curve.rs`](src/curve.rs) | The closed form, and the walk across boundaries. Pure functions, no storage. |
| [`src/implementation.rs`](src/implementation.rs) | The contract. `catch_up` is the identical write every call makes; the rest add their own changes on top. |
| [`tests/curve.rs`](tests/curve.rs) | The closed form against a step-by-step simulation of the flow it solves. |
| [`tests/test.rs`](tests/test.rs) | The pool end to end: one order, a crowd in one block in either order, what must not share a block, money. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | The guest against the native build, and gas. |

## One order, and two

From [`an_order_sells_a_sliver_every_block`](tests/test.rs): the pool holds a billion of
each token, a price of 1, and charges 0.3%. Ana sells 10 million of token 0 over four
10-second intervals. Her order sells a sliver every second until the boundary, the
fee comes off each sliver and stays in the pool, and when it ends she has 9,871,578
of token 1. One swap of all of it would have paid 9,871,580. Selling one way only, a
constant-product pool's price depends only on its reserves, so time spreads the sale
without changing its price; the two units are rounding, which always favours the pool.

From [`opposite_orders_meet_at_the_price`](tests/test.rs): Ana sells 10 million of
token 0 and Ben 10 million of token 1, in the same block, over the same time. Their
slivers meet at the pool's price. Each gets 9,969,998: the full amount less the fee,
and two units of rounding. The price never moves. Two swaps would each have moved it,
and paid for it.

## How a stretch is filled

Orders on each side sell their token at a steady rate: `a` of token 0 a second and `b`
of token 1. Filled a sliver at a time, each at the pool's price as it then is, the
reserves follow `dx/dt = a − b·x/y` with `x·y` fixed. With `u = √(x₀·b)`,
`v = √(y₀·a)`, `s = 2t·√(a·b/(x₀·y₀))` and `D = 1 − e^−s`, that comes to:

```text
x(t) = x₀ · v·(2u + D·(v − u)) / (u·(2v + D·(u − v))),        y(t) = x₀·y₀ / x(t)
```

As `t` grows, the price settles where the two flows are worth the same. Whatever came
in and is not in the pool was paid out: token 1 to the orders selling token 0, and
token 0 to those selling token 1. Each side's pay goes into a counter of what a unit
of rate has earned, so an order's proceeds are its rate times the counter's growth
since it last collected. An order never needs to be visited while it runs.

The tests check the closed form against a fourth-order Runge–Kutta simulation of the
flow, on pools from a thousand units to 10^30 and stretches from a second to 12 days.
The two agree to a part in 10^9. A stretch filled in two parts agrees with one filled
at once to a part in 10^12, so how often the pool is touched hardly matters.

## Use the pool

Deploy and `initialize(terms)` in one transaction: the two tokens, the seconds
between boundaries, the fee (at most 1%), and the least an order may sell. Give the
pool an allowance before any call that pays it.

| Call | What it does |
| --- | --- |
| `deposit(most, min_shares)` | Add liquidity in the pool's proportions. The first deposit sets the price and locks 1,000 shares. |
| `place(id, side, amount, intervals)` | Sell `amount` of token `side` until the boundary `intervals` (1 to 64) from now. |
| `withdraw(id)` | Collect what the order has earned. Once it has ended, also get back its leftover, and close it. |
| `cancel(id)` | Stop the order: collect what it earned and get back what it did not sell. |
| `swap(side_in, amount_in, min_out)` | An instant swap. One a block. |
| `redeem(shares)` | Queue shares to leave. Returns the batch they leave with. |
| `claim(batch)` | Collect the batch's payout, once a later second has paid it. |
| `poke()` | Catch the pool up. Every call above does it first. |

Views bring the pool forward without writing anything: `pool()`, `payout(owner, id)`,
`quote(side_in, amount_in)`, `order(owner, id)`, `shares_of(owner)`,
`redemption(owner, batch)` and `batch()`.

## What it costs

From the guest test, with an hour between boundaries:

| Call | Gas |
| --- | ---: |
| `place` | 0.46–0.50M |
| `withdraw` | 0.42–0.50M |
| `cancel` | 0.54M |
| `swap` | 0.58M |
| `deposit`, the first | 0.58M |
| `redeem`, `claim` | 0.41M, 0.50M |
| The first call after a year, across 64 boundaries where orders end | 7.8M |

Each includes the catch-up of its block, and any token transfers. The contract is
58,641 bytes of the 64 KiB cap, built with `opt-level = "z"`.

## Incentives, DoS and limits

| Concern | Design | Test |
| --- | --- | --- |
| A long order front-run when placed | It does not trade when placed. It sells a sliver a second from then on, so a sandwich must hold the price off, block after block, against arbitrage. | `arbitrage_brings_the_price_back` |
| Two swaps against one block's reserves | One swap a block, under an exclusive lock | `one_swap_a_block` |
| Liquidity leaving beside a swap | A redemption is paid in a later block, at the reserves the swap left, so it takes its part of the swap and cannot leave the swap a better price at the cost of those who stay | `those_who_stay_do_not_pay_for_those_who_leave`, `liquidity_changes_share_a_block_with_the_swap` |
| Blocking arbitrage | Deposits and redemptions share a swap's block. Only a swap can take it. | `liquidity_changes_share_a_block_with_the_swap` |
| Collecting an order twice | Its record is written with an exclusive lock | `an_order_is_collected_once_a_block` |
| Claiming a redemption twice | Each claim takes the whole redemption out of a `Balance`; the runtime commits one | `a_redemption_is_claimed_once` |
| Two first deposits, each setting a price | Exclusive | `an_empty_pool_waits_for_liquidity` |
| Liquidity that arrives for an order's fee and leaves | The fee comes out of each sliver as it sells, so a provider earns it only while in | `a_provider_earns_the_fee_only_while_in` |
| A pool left idle | The walk stops at the last boundary an order ends at: at most 65, 7.8M gas | `a_long_idle_pool_catches_up_in_one_call`, guest test |
| Spam orders | `min_order`; an order pays for its own storage and adds to one boundary. The walk's length depends on boundaries, not orders. | `a_crowd_in_one_block_matches_the_walk` |
| Rounding | Reserves round up, payments down, `x·y` never shrinks, and the pool always holds its reserves, what its orders have not sold and what they have earned | `what_comes_in_is_kept_or_paid`, `the_pool_always_holds_what_it_owes` |
| A clock that cannot move | Nothing in the walk can fail: a value that would not fit is clamped | `what_comes_in_is_kept_or_paid` (pools to 2^100, rates to 2^120) |

Weakening any of the four locks fails the test beside it. I checked each by mutation.

What it does not protect against:

- **A pool nobody arbitrages.** Long orders trade at whatever price the pool has. A
  TWAMM relies on arbitrageurs to keep that price at the market's. An order selling a
  large share of the pool's depth a second pays for the price it moves between
  arbitrages. Spread it over more time.
- **Whoever orders the block.** A proposer, or anyone who wins the swap slot block
  after block, can hold the price off the market's while an order sells. It costs them
  the round trip, and more the longer they hold it.
- **Slippage on redemptions.** A redemption is paid at the reserves of a later second,
  so it has no minimum amounts.
- **Lopsided flows.** The closed form keeps its precision while neither side's flow is
  worth more than about 2^60 times the other's. Past that, the pool still never pays
  out more than it has, but splits what it pays less exactly.
- **Its tokens.** The pool trusts the two tokens it is given.
- It is a teaching example, not a production AMM: there is no price oracle, no
  protocol fee, and no flash swap.

## Try a change

In [`tests/common/mod.rs`](tests/common/mod.rs), set `FEE_BPS` to 0 and run
`cargo test -p drip --locked --test test opposite_orders`. Ana and Ben now each get
9,999,998: all of it, but for rounding. Change the test to expect it.

Then make Ben sell 20 million instead. The flows no longer balance: the price of
token 0 rises as Ben's extra flow buys it, and Ben, selling twice as much, gets less
than twice as much.
