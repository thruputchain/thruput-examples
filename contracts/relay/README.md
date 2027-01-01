# Relay: hand your vote on, and nobody can switch it at the last minute

An assembly that decides motions by vote: a co-op, a union branch, a club, a
DAO's council. A member who does not vote can hand its vote on to people it
trusts, ranked. Their votes decide its weight, and they may hand it on in turn.
This is *liquid democracy*.

Handing votes on has two familiar failures. A chain can go nowhere: your
delegate does not vote and delegates to nobody, or two members delegate to each
other, and every vote behind them is lost. And the people you trust can turn:
a delegate who voted yes the week before can switch to no in the last hour,
taking every vote that follows it, with no time left for those voters to
object.

Relay answers both:

- **Rank up to three delegates.** Your weight takes the shortest chain of
  delegations that ends at someone who voted, and among equally short chains,
  the one you ranked highest. A cycle or an absent delegate only loses your vote
  if nobody you ranked can reach a vote. This is *breadth-first delegation*,
  from Brill, Delemazure, George, Lackner and Schmidt-Kraepelin, "Liquid
  Democracy with Ranked Delegations" (AAAI 2022).
- **Every motion has a freeze.** From the freeze to the close, the votes and
  delegations that others follow are fixed. A vote cast in that window is
  *late*: it counts for the member who cast it, and for nobody who follows them.
  A delegator has the whole window to see where its weight goes, and to vote
  itself instead.

In the tests, a bakery run by its seven workers decides whether to open on
Sundays. Each worker holds shares:

| Member | Shares | Before the freeze | After the freeze | Its weight goes to |
| --- | --- | --- | --- | --- |
| Ana | 3 | ranks Ben | | Cal's yes, 2 hops |
| Ben | 2 | ranks Cal | | Cal's yes, 1 hop |
| Cal | 1 | votes yes | votes no, late | its own no |
| Dee | 2 | ranks Fay, then Eve | | Eve's no, 1 hop |
| Eve | 1 | votes no | | its own no |
| Fay | 1 | ranks Dee | votes yes, late | its own yes |
| Gus | 1 | ranks Ana, then Eve | | Eve's no, 1 hop |

Yes wins, 6 to 5.

- Dee and Fay rank each other. With one delegate each, their three shares would
  be lost. Dee ranked Eve second, so both reach Eve's no instead.
- Gus ranks Ana first, but Ana did not vote: her weight goes two more hops, to
  Cal, whom Gus never chose. Eve, his second choice, voted herself, so Gus's
  weight goes to Eve.
- After the freeze, Cal switches to no. That moves Cal's one share. Ana and Ben
  still count for the yes Cal stood for at the freeze. Had Cal's switch carried
  them, no would have won 10 to 1.
- Fay sees her weight reach Eve's no, and votes yes herself.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Run

Complete the [setup](../../README.md#setup).
From the repository root, without a node or npm:

```sh
cargo test -p relay --locked
```

Expected: **27 tests pass**, and 3 RV32 tests are ignored. The expected
exceptions can appear in the test output; the final result is what determines
success.

To run the same scenarios on the RV32 artifact, under the guest's gas meter,
with the [CLI](../../README.md#setup):

```sh
thruput test -p relay -- --nocapture
```

Expected: **3 tests pass**, and the largest calls print their gas. A tally of a
full assembly of 768 members, each ranking three others, along a chain of 767
hops, is the largest, at about 31 million.

## Read

1. [`delegation.rs`](src/delegation.rs): the rule. How a member's weight finds
   its way, why a shorter chain wins, and why the rule is consistent.
2. [`implementation.rs`](src/implementation.rs): the roster, motions and their
   freeze, votes and late votes, and the tally. The storage struct's docs say
   what may share a block.
3. [`tests/delegation.rs`](tests/delegation.rs): the rule, checked against a
   brute-force search of every chain on 3,000 small assemblies, and for
   consistency on large ones. One test shows the inconsistency of following
   first choices first.
4. [`tests/test.rs`](tests/test.rs): the bakery, the freeze, 300 members acting
   in one block, 120 changes committed in opposite orders, the limits, and the
   storage a seat costs.

## How it works

- **Enroll.** The chair starts the assembly with a *notice* and a *quiet*
  period, then enrolls members with their weights, up to 64 a call and 768 in
  all. Seats are numbered in the order members are enrolled.
- **Delegate.** Any time, a member ranks up to three other members with
  `delegate`. The ranking carries over from motion to motion. An empty ranking
  delegates to nobody.
- **Table.** The chair tables one motion at a time, with two to eight options,
  a freeze at least the notice away, and a close at least the quiet period
  after the freeze.
- **Vote.** Before the freeze, `vote` casts a member's vote, which its
  delegators follow, and `retract` takes it back. From the freeze to the close,
  `vote` casts a late vote, and `retract` takes back only the late vote. A
  ranking changed after the freeze waits for the next motion: this one is
  counted with the ranking the member's delegators saw.
- **Tally.** After the close, anyone tallies. Each member's weight goes to its
  late vote if it cast one, and otherwise along its chain, as the chains stood
  at the freeze, to a vote cast before the freeze. The outcome gives each
  option's weight, the weight no chain reached, the winner unless there is a
  tie, the most weight any one member decided, and the longest chain followed.
  `preview` counts as if the motion closed now, and `route` shows where one
  member's weight goes.

### The rule

A breadth-first search from everyone who voted, backward along the
delegations, gives each member its distance from a vote. A member's next hop is
its highest-ranked delegate one hop nearer. That takes time linear in the
members and their delegations, and gives the shortest chain, with ties broken
by rank from the member outward.

Shorter chains win because every hop past the first is someone the member did
not choose. Gus trusts Ana, not Cal, and Ana left her vote to Cal.

The rule is *consistent*: if your chain passes through Ben, the rest of it is
Ben's own chain, so your weight ends at the vote his weight does. Following
first choices as far as they go, and backing up where a chain fails, is not.
There, your chain can pass through Ben and end somewhere his own never reaches,
because the members already on your chain are not on his. A test builds such a
case.

### The freeze

Before the freeze, a delegate's vote is what its delegators asked for: they
chose to follow it. After the freeze, a switch would land where nobody could
answer it. So the freeze splits a member's vote in two: the vote it stood for
at the freeze, which its delegators follow, and its late vote, which decides its
own weight only. Rankings split the same way, since changing one after the
freeze would also move other members' weight.

## Why it is a Thruput example

1. **Members never conflict.** Each member's votes and ranking are one stored
   record that only it writes, and nothing sums them until the tally. In the
   tests, 300 members vote and delegate in one block. 120 votes and rankings,
   all executed before any of them commits, are committed in opposite orders in
   two assemblies, and the outcomes are identical. Token-voting contracts
   usually allow one hop of delegation, because they keep each delegate's total
   up to date as delegations change. With chains, a change would have to
   rewrite every total downstream.
2. **The whole graph is resolved in one call.** The tally reads every record
   and resolves every chain, with no running totals to keep. In the guest, a
   full assembly of 768 members, with three rankings each and a chain of 767
   hops, tallies in about 31 million gas, 3% of a transaction's limit.
3. **Memory, not gas, is what bounds it.** A call's heap is what is left of the
   guest's 64 KiB after the stack and statics, about 34 KiB, and it is never
   freed during the call. So a stored ranking is a fixed array, which reads
   without allocating, and the count keeps each member in 12 bytes and numbers
   seats with `u16`: about 30 bytes a member in all. A tally of 832 members fits
   in the guest, and one of 864 runs out of memory; 768 leaves a margin.
4. **Identical writes merge.** Tallies write the same outcome whoever runs
   them, so two in one block both commit. A member's two different changes in
   one block rewrite its one record differently, so the second is left out of
   the block.

## Incentives, DoS and limits

| Concern | Design | Test |
| --- | --- | --- |
| Votes lost in a cycle or at an absent delegate | Ranked delegates, followed by the shortest chain | `a_second_choice_rescues_a_vote_from_a_cycle_or_an_absent_delegate` |
| A delegate switching its delegators at the last minute | Votes and rankings that others follow are fixed at the freeze; a late vote counts only for its caster | `a_delegate_cannot_switch_its_delegators_at_the_last_minute`, `a_new_ranking_waits_for_the_next_motion` |
| Weight passing through a delegate to a vote the delegate's own weight does not reach | Breadth-first delegation is consistent | `whoever_carries_your_weight_carries_it_as_their_own`, `first_choices_first_can_carry_your_weight_where_your_delegate_does_not_go` |
| The chair rushing a motion | A motion's freeze is at least the notice away, and its close at least the quiet period after it, both fixed at the start | `a_motion_gives_members_time` |
| The electorate changing under a count | Nobody is enrolled while a motion is pending | `a_pending_motion_fixes_the_roster_and_the_agenda` |
| A count nobody runs | Anyone may tally after the close | `who_may_do_what` |
| A tally too large to run | At most 768 members and three rankings each; linear time; about 31 million gas at worst | `guest_costs` |
| Draining the assembly's storage tokens | Only the chair's enrollments create storage. A member only rewrites its own record, within what `seat_storage_cost` covers | `members_never_cost_more_than_their_seats` |
| Counts overflowing | Weights add up to at most `u32::MAX` | `the_roster_has_limits` |
| The block producer's order | The count depends on the records alone | `the_order_of_a_blocks_changes_does_not_matter` |

What it does not protect against:

- **The chair.** The chair decides who is a member, with what weight, and which
  motions come up, and when.
- **Votes are public.** Anyone can see who voted for what, and who delegates to
  whom, so votes can be bought or coerced.
- **Concentration.** A popular delegate can carry much of the assembly. The
  outcome's `heaviest` reports the most weight one member decided; nothing caps
  it.
- **A delegator who does not look.** The freeze protects a delegator who checks
  its route in the quiet period. One who does not follows the vote its chain
  stood for at the freeze, which is what it asked for.
- **Plurality only.** The winner is the option with the most weight; there is no
  quorum or threshold.

## Use it

Deploy the assembly and call `initialize(terms)` in one transaction, so nobody
can start it first. Before or in that transaction, send the assembly's address
native tokens for its own storage, and `seat_storage_cost(baseDataItemCost,
bytestringCostPerByte)` for every seat, from the RPC's storage costs. Then
`enroll` members, `table` a motion, and let members `delegate` and `vote`. A
wallet can show a member `route(seat)` during the quiet period.

## Try a change

Remove the freeze. In `mark` in
[`implementation.rs`](src/implementation.rs), drop the `if` and always set
`ballot.vote = option` and `ballot.late = None`. Rerun:

```sh
cargo test -p relay --locked --test test
```

Four tests now fail. In
`a_delegate_cannot_switch_its_delegators_at_the_last_minute`, Cal's switch
after the freeze carries Ana and Ben to no, and the bakery's count changes with
it.
