# Trunk: a line a street pays for together, where lowballing never helps

A line a street pays for together: fibre, a water main, a private road. Each
house pays an equal part of every segment it uses, never more than it bid. A
house that will not pay its part is left off.

A shared line is hard to pay for fairly. Split the whole cost equally, and the
houses nearest the source pay for the far ones' long runs; they drop out, the
rest pay more, and more drop out. Ask each house what a connection is worth to
it, and each has a reason to say less: if the neighbours pay anyway, the line
still comes.

Trunk splits each segment's cost equally among the houses beyond it, so a
house pays only for the segments between it and the source. It asks each house
for a bid, then connects the largest set of houses that can all pay their
parts. This is Moulin's mechanism, with Shapley-value shares. Because adding a
house never raises anyone's part, bidding what a connection is really worth is
best, whatever the neighbours bid. No group of neighbours can do better by
bidding together either. The builder is paid what it builds costs.

In the tests, Mill Lane plans a line to a junction, drops to Ana and Ben there,
and on to a bend with a drop to Cal and a long driveway to Dee:

```text
source --1,200-- junction --300-- Ana
                    |------300-- Ben
                    '------600-- bend --200-- Cal
                                  '----2,000-- Dee
```

| House | Worth | Alone | If all four were connected | Pays |
| --- | --- | --- | --- | --- |
| Ana | 800 | 1,500 | 600 | 700 |
| Ben | 750 | 1,500 | 600 | 700 |
| Cal | 1,200 | 2,000 | 800 | 1,200 |
| Dee | 1,000 | 3,800 | 2,600 | nothing: left off, bid returned |

Dee cannot pay for her driveway, so she is left off, and the other three pay
for the junction and the bend among them. The builder is paid 2,600, what the
segments it builds cost. Had Ben bid 650 to pay less, he would have been left
off at 700, and without him Ana and Cal could not pay for the lane either:
nothing would have been built.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Run

Complete the [setup](../../README.md#setup).
From the repo root, without a node or npm:

```sh
cargo test -p trunk --locked
```

Expected: **24 tests pass**, and 3 RV32 tests are ignored. The expected
exceptions can appear in the test output; the final result is what determines
success.

To run the same scenarios on the RV32 artifact, under the guest's gas meter,
with the [CLI](../../README.md#setup):

```sh
thruput test -p trunk -- --nocapture
```

Expected: **3 tests pass**, and the largest calls print their gas. Settling a
full plan of 64 segments, in 63 rounds, is the largest, at about 5.9 million.

## Read

1. [`share.rs`](src/share.rs): the mechanism. How a segment's cost is split,
   which houses are dropped, and why bidding your true value is best.
2. [`implementation.rs`](src/implementation.rs): `extend`, `bid`, `settle` and
   `claim`, and the comment on each write that says whether it merges or locks.
3. [`tests/share.rs`](tests/share.rs): the mechanism's claims, checked on
   random plans. Single houses and groups of houses try other bids, and every
   subset of the bidders is checked against the houses connected.
4. [`tests/test.rs`](tests/test.rs): Mill Lane, a street of 63 houses bidding in
   one block, every lock refused at commit, the limits, and random bids and
   claims that keep the line holding exactly what it owes.

## How it works

- **Plan.** The builder starts a line with a token and a close time, then adds
  segments with `extend`: each continues the source or an earlier segment, has
  a cost, and may have a house at its end. A plan has at most 64 segments.
- **Bid.** Until the close, the house at a segment bids the most it will pay to
  be connected. The bid is escrowed, on an allowance. A new bid replaces the
  last, and zero withdraws it. `quote` shows what the house would pay if every
  house bidding now were connected, and `preview` the outcome if bidding closed
  now.
- **Settle.** After the close, anyone settles: the mechanism decides who is
  connected and what each pays, and the outcome is stored. No money moves.
- **Claim.** Anyone claims for a house: its price goes to the builder, and the
  rest of its bid back to the house. A house left off gets its whole bid back.

### The mechanism

With a given set of houses connected, each segment's cost is split equally
among the connected houses beyond it, each part rounded up. A house's price is
the sum of its parts along its way to the source. Settling starts with every
house that bid, drops every house whose bid is below its price, prices the rest
again, and stops when nobody is dropped.

Connecting one more house only splits the segments it shares more ways, so it
never raises a price. This is cross-monotonicity, and by Moulin's theorem
(1999) it gives the mechanism its properties:

- **No house pays more than it bid.** A house left off pays nothing.
- **Bidding what a connection is worth is best**, whatever the others bid. A
  lower bid never lowers the house's price: it can only leave fewer neighbours
  to share with, or leave the house off. A higher bid only changes anything when
  it connects the house at a price above what the connection is worth.
- **No group gains by bidding together.** No set of houses can change their
  bids so that each does at least as well and one does better.
- **The order of drops does not matter.** A house dropped in one round would be
  dropped in any order. The result is the largest set of houses that can all pay
  their prices.
- **The builder is paid at least its cost.** Rounding each part up adds less than
  one unit per connected house per segment.

`tests/share.rs` checks each claim on 2,000 random plans of up to 10 segments,
against deviations by single houses and by groups of two or three, and against
every subset of the bidders.

## Why it is a Thruput example

**A street bids at once.** Each bid is its own stored value, keyed by its
segment, and the escrow it pays into is the token's balance, which merges a
block's increases. 63 houses bid in one block and are claimed for in one block,
and nothing conflicts (`a_street_bids_in_one_block`). Since the outcome does not
depend on the order of bids, a crowd at the close has nothing to race for.

**The chain runs the whole mechanism.** Settling a full plan takes up to 63
rounds over 64 segments, about 5.9 million gas, under 1% of a transaction's
1 billion. Most of it is reading the plan and the bids: 128 cold reads at
about 37,000 each. The rounds themselves cost about 0.7 million.

**Locks only where a merge would double-count.** Identical writes to one key
merge, and that is wrong in two places. Settlement is the opposite case.

| Write | Merges or locks | Test |
| --- | --- | --- |
| The bid, in `bid` | Locks. Two identical bids in one block would write the same value and merge, and both would take the difference. | `a_house_bids_once_a_block` |
| The bid's delete, in `claim` | Locks. Two claims in one block would both delete the bid, the deletes would merge, and both would pay out. | `a_bid_is_claimed_once` |
| The outcome, in `settle` | Merges. Settling moves no money, and every settlement in a block computes the same outcome from the same bids. | `settlements_in_one_block_merge` |

Making either lock an ordinary write fails the test beside it, and locking the
outcome fails its test too. A house is one bidder, so one write a block to its
own bid costs nothing.

## Incentives, limits and DoS

| Concern | Design | Test |
| --- | --- | --- |
| A house lowballing to pay less | A lower bid never lowers a price | `lowballing_cuts_off_the_lowballer`, `truthful_bidding_is_best` |
| A house overbidding to be sure of a connection | A higher bid only matters when the price is above its worth | `overbidding_can_cost_more_than_a_connection_is_worth`, `truthful_bidding_is_best` |
| Neighbours colluding | No group gains by bidding otherwise together | `no_group_gains_by_bidding_together` |
| Paying more than a house agreed to | A connected house's price is at most its bid | `the_builder_is_paid_at_least_its_cost` |
| The builder building at a loss | Each part is rounded up | `the_builder_is_paid_at_least_its_cost` |
| The builder changing the plan under the bidders | A segment can only be added, and only continue one already planned, so nobody's way to the source changes and no price rises | `extending_the_plan_never_raises_a_price` |
| Bids from anyone but the house | Only the house at a segment bids for it, and the builder names it | `only_the_house_bids_for_its_segment` |
| A settlement too large to run | At most 64 segments: about 5.9 million gas at worst | `guest_costs` |
| An outcome past the 1 KiB limit on a returned value | A full one encodes in at most 656 bytes | `a_full_outcome_fits_a_return` |
| Prices that overflow | The plan's costs must add up to at most `u64::MAX`, and no price exceeds them | `a_plan_costs_at_most_a_u64` |
| Escrow stuck before the close | A house may withdraw its bid until then | `a_bid_can_be_raised_lowered_and_withdrawn` |
| Escrow stuck after the close | Anyone may settle, and anyone may claim for any house | `mill_lane_shares_its_line` |
| Paying a bid out twice | Exclusive bid writes and deletes | `a_house_bids_once_a_block`, `a_bid_is_claimed_once` |
| Funds that go missing | The line always holds every bid not yet claimed, and pays out exactly its outcome | `the_line_holds_what_it_owes` |

## What it does not do

- **It does not build everything worth building.** No mechanism can be
  truthful, pay its builder exactly, and always build the most valuable network
  (Moulin and Shenker, 2001). Three houses that value a 100 segment at 70, 20
  and 20 cannot pay 34 each; two drop, the third cannot pay 100 alone, and
  nothing is built, though together they value it at 110
  (`a_segment_worth_building_can_go_unbuilt`).
- **It trusts the builder's plan and the builder to build.** The costs are the
  builder's, and published before anyone bids. A real line would pay the
  builder as segments are laid, or hold a bond.
- **Bids are public.** Truthful bidding is best even so, but every house's bid
  is on chain.
- **Escrow is the whole bid.** A house locks up the most it will pay until the
  line settles, even though it pays at most that.
- **The builder may add houses.** Adding one never raises a price, but a
  builder could add a house of its own to fill out the line. It would pay that
  house's price itself.

## Try a change

Round each part down instead of up. In `fill_prices` in
[`share.rs`](src/share.rs), replace `segment.cost.div_ceil(...)` with
`segment.cost / ...`, and rerun. The contract tests still pass: Mill Lane's
costs divide evenly. But `the_builder_is_paid_at_least_its_cost` fails: where
a cost does not divide evenly among the houses beyond it, the builder is now
paid up to a unit less per house per segment than what it builds costs.
Prices still never rise as houses join, so truthful bidding is still best: what
the rounding direction decides is who absorbs the remainder.
