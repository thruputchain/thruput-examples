# Vouch: a web of trust that the chain admits members from

A community with no sign-up form and no admin. Members vouch for up to six
people each. Once an epoch, anyone can *tally*: the contract reads the web of
vouches out from the founder, the *seed*, runs a trust metric over all of it,
and records whom it admits. Each member admitted may claim a stipend, once a
tally.

The point of a trust metric is fakes. Anyone can make up as many accounts as
they like, and have them vouch for each other. The metric here is the one
[Advogato](src/web.rs) used: trust flows out from the seed along vouches, and
every member it reaches keeps one unit and passes the rest on, up to a
*capacity* that shrinks with each level away from the seed. Who is admitted is
a maximum flow. Every unit that reaches a fake has come through a real member
who vouched for one. So however large a swarm of fakes is, and however its
members vouch for each other, it is admitted no more than the sum of `c - 1`
over the real members who vouched into it, where `c` is each one's capacity.
The organizer sets the capacities, and with them how much one careless or
dishonest member can let in.

What makes it a Thruput example is what a tally asks of the chain:

- **A maximum flow over the whole web, in one transaction.** A tally reads up
  to 43 lists of vouches, finds up to 259 members, searches for trust once for
  each member it admits, and writes every membership. At the largest, that is
  5.8 million gas in the RV32 guest, well inside one transaction. Systems that
  score a social graph for fakes usually do it off chain and post the result,
  and whoever posts it has to be trusted. Here the contract runs the metric
  itself.
- **A web a crowd adds to at once.** Vouching writes only the voucher's own
  list. There is no list of members and no member count to update: a tally
  finds the members by following vouches from the seed. So any number of
  people vouch in one block without conflict. A tally in that same block
  conflicts with none of them either, because it reads the vouches as they
  stood when the block began.
- **Stipends a crowd claims at once.** A claim writes only the member's own
  record and decreases the pool's balance by an amount that merges with other
  claims. All 259 members of the largest web claim in one block.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p vouch --locked
```

Expected: **20 tests pass**, in two files, and two RV32 tests are ignored.
Expected exceptions can appear in the output; the final result is what
determines success.

[`tests/web.rs`](tests/web.rs) runs the metric on its own, mostly against
simple, independent versions over thousands of random webs. The web it finds is
what a plain breadth-first search finds, and it never holds more than 259
members. The flow it finds is as large as a plain augmenting-path search finds,
and the members it admits can all be sent trust at once. Another vouch never
admits fewer. Over 3,000 random attacks, fakes are never admitted past what
their real vouchers can pass on, and never cost real members more places than
they take. A swarm behind one member takes exactly what that member can pass
on, and a fake can take a real member's place.

[`tests/test.rs`](tests/test.rs) runs the contract. A tally admits everyone
trust reaches. A vouch counts from the next tally, and a tally lands beside a
vouch in its block. There is one tally an epoch, and epochs never run out,
however short they are. There is one claim a tally. A swarm of 1,203 fakes
behind one member at level 1 gets five in. A claim waits for funds. The largest
web vouches in one block and claims in one block, in either order, under the
network's storage prices, and the vouch fees pay for what it stores. The terms
are checked once.

With the CLI installed, build the two RV32 artifacts the guest tests load, and
run them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p vouch
thruput test -p vouch
```

They tally, in the RV32 guest:

| Web | Capacities | Members admitted | Gas |
| --- | --- | ---: | ---: |
| The largest: everyone above the last level vouches for six new members | `[259, 43, 7, 1]` | 259 | 5.78M |
| Tangled: vouches reach back up and across levels too | `[259, 43, 7, 1]` | 85 | 2.29M |
| Tangled | `[120, 12, 3, 1]` | 49 | 1.39M |
| Tangled | `[60, 4, 2, 1]` | 17 | 1.07M |

About 2 million of a tally's gas is reading the lists. The rest is about 14,000
for each member admitted: a search, and a write of their membership.
`TALLY_GAS` is 12 million, twice the largest.

Memory, not gas, is what bounds the web. A tally allocates each of its arrays
once, and never grows one, so the largest web is the most memory a tally can
take: about 60 bytes a member. At six vouches and four levels, the largest web
leaves 8 to 12 KiB of the guest's 64 KiB free. At seven vouches, 400 members,
it leaves less than 4 KiB; at eight, 585 members, the tally runs out of memory.

## How a tally admits

From [the first test](tests/test.rs), with capacities `[10, 4, 2, 1]`:

| Member | Vouches for | Level | Admitted |
| ------ | ----------- | ----: | :------: |
| Seed   | Alice, Bob | 0 | yes |
| Alice  | Carol | 1 | yes |
| Bob    | | 1 | yes |
| Carol  | | 2 | yes |
| Dave   | Erin | | no |
| Erin   | | | no |

Nobody within reach vouches for Dave, so the tally never reads his vouches, and
neither he nor Erin is in the web.

The metric, in [`web.rs`](src/web.rs):

- **Levels.** A member's level is how many vouches separate them from the seed.
  The web reaches four levels, 0 to 3. Each member above the last vouches for
  at most six people, so a web holds at most 1 + 6 + 36 + 216 = 259 members,
  and a tally reads the lists of at most 43.
- **Capacities.** Each level has one, set when the community starts, and none
  is larger than the one above it. A member at a level of capacity `c` keeps one
  unit of trust and passes on at most `c - 1`. The last level's capacity is 1:
  its members are admitted, but pass nothing on, so their vouches are never
  read.
- **The flow.** The seed's capacity is all the trust there is. The tally sends
  it out one unit at a time, each along a shortest path it can still take, and
  admits whoever the unit reaches. A search can also send trust back the way
  some has already come, which reroutes it. That is what makes the result a
  maximum flow, so that the web admits as many members as its capacities
  allow. Searches are breadth-first, so when trust runs short, members nearer
  the seed, and those named earlier in a list, are admitted first.

With capacities `[40, 6, 3, 1]`, Mallory, at level 1, vouches for three fakes,
and each fake vouches for six more: 1,203 in all, of which the 21 nearest are
within the web's reach. Mallory can pass on 5. The tally admits Mallory and
five fakes, and every real member.

## Why it holds up

- **Fakes are held to what their vouchers can pass on.** All the trust a group
  of fakes receives comes in through vouches from real members, and each of
  those passes on at most their capacity less one, whatever the fakes do among
  themselves. This holds for any flow, not just a maximum one.
  `fakes_get_no_more_than_their_vouchers_can_pass_on` checks it over 3,000
  random attacks. `a_swarm_takes_all_its_voucher_can_pass_on` shows that the
  bound is reached.
- **The capacities are the organizer's lever.** A member at level 1 who turns
  bad brings in at most `capacities[1] - 1` fakes, each drawing a stipend once
  a tally. Smaller capacities let in fewer fakes, and fewer real members too
  when vouches are sparse. Pick them by what a membership is worth.
- **No swarm can crowd real members out of the web.** The web's size is
  bounded by construction, not by a cap that fills up, so everyone within
  reach of the seed is in it and considered, however many fakes there are.
- **Fakes cost real members no more places than they take.** Fakes do compete
  for trust. When it runs short, a unit that reaches a fake might have reached
  a real member, so a fake can take a real member's place:
  `a_fake_can_take_a_real_members_place` shows one. But against the same web
  with the fakes and the vouches for them taken out, the real members
  admitted are fewer by at most the number of fakes admitted, and that number
  is held to the bound above. Of the 3,000 random attacks, 553 cost real
  members places, and none cost more than the fakes took.
- **A tally is bounded.** At most 43 reads, 259 searches and 259 writes, in
  fixed memory. `TALLY_GAS` is twice the most it measures in the guest.
- **Vouches and claims do not conflict.** Vouching writes only the voucher's
  list. Claiming writes only the member's claim record, and the pool's balance,
  whose decreases merge. A tally reads the vouches as they stood when its block
  began, so a vouch in the same block counts from the next tally, and neither
  conflicts with the other.
- **Once is once.** A tally writes the latest tally exclusively, so two in one
  block conflict, and in a later block of the epoch the second is refused. A
  claim writes the member's claim record exclusively, so two claims for one
  member in one block conflict.
- **Vouchers pay for what they store.** Each vouch pays the vouch fee, which
  covers the voucher's list and, for each person named, a membership record and
  a claim record. `vouch_fee_needed` sizes it from the network's price of a
  full list. Every record a tally or a claim can create has been paid for, by a
  vouch that named its member or, for the seed, by the organizer, so neither
  runs the community short of deposits. The fee is not refunded; it stays as
  the community's storage reserve.
- **Nobody runs the community.** The organizer starts it as its seed and sets
  the terms. After that they have the seed's vouches, and nothing else: no
  pause, no withdrawal, no change of terms.

What it does not protect against:

- **Every member can bring in fakes, up to their capacity.** The metric limits
  fakes; it does not detect them. A member at a level of capacity 7 can make up
  six accounts and draw seven stipends a tally. Withdrawing the vouches that
  reach them removes them from the next tally.
- **The seed is the root of trust.** Whoever starts the community chooses who is
  at level 1, and can cut off a whole branch by withdrawing a vouch. A seed
  that turns bad can admit fakes up to its own capacity.
- **A membership is an account, not a person.** Members can lend or sell theirs.
- **Tokens are trusted.** The stipend is whatever token the organizer names. A
  stipend of the native token is refused, because the community's own native
  tokens pay for its storage.
- **A short pool pays the earliest claims.** Claims beyond what the pool holds
  fail, and can be made again once someone sends more.
- **Block producers choose what to include.** One can delay a tally, but anyone
  can tally at any time in the epoch.

## Use it

The organizer deploys the contract and calls `initialize(terms)` in one
transaction. On a network that prices storage, they first send the contract's
address native tokens for its own items: the community, the latest tally, and
the seed's membership and claim records. They set `vouch_fee` to at least
`vouch_fee_needed(item)`, where `item` is the network's price of a 196-byte
data item (`baseDataItemCost` plus 196 times `bytestringCostPerByte` in the
RPC's storage costs). Anyone funds the stipends by sending the stipend token to
the contract's address.

A member grants the contract an allowance on the native token for the vouch
fee, and calls `vouch(people)` with up to six others, each once. A new call
replaces the old list; an empty one withdraws every vouch.

Once an epoch, anyone calls `tally()` with a gas limit of `TALLY_GAS`. Anyone
can then call `claim(member)` for any member it admitted, and the member is
paid.

`is_member(address)` and `membership(address)` answer for the latest tally.
Another contract can call them to gate its own privileges: posting, voting, a
faucet.

## Read

1. [`web.rs`](src/web.rs): the metric. `discover` reads the web level by level,
   and `admit` finds the flow. `Flow` holds two places for each member, where
   trust arrives and where they pass it on.
2. [Implementation](src/implementation.rs): `vouch` for the fee, `tally` for
   the metric and its exclusive write, `claim` for the stipend.
3. [Metric tests](tests/web.rs): the random webs and attacks, and the
   independent versions they are checked against.
4. [Native tests](tests/test.rs): `env.transaction().build()` executes several
   transactions before any commits, which is how a test puts them in one block.
   `conflicts` shows why a transaction was left out.
5. [RV32 tests](tests/test_rv32.rs): the largest web and tangled ones, in the
   guest.

## Try a change

In `Flow::augment` in [`web.rs`](src/web.rs), change
`if self.carried[edge] > 0` to `if false`, so that a search never sends trust
back along a vouch, and rerun. `the_flow_is_a_maximum` fails: without
rerouting, an early search can send trust down a path that later strands
someone else, and the web admits fewer members than it could. The attack test
still passes, since the bound on fakes holds for any flow.

In `claim`, replace `claimed.set_exclusive(&epoch)` with
`claimed.set(&epoch)` and rerun. `a_member_claims_once_a_tally` fails: both
claims commit, because identical writes merge, and Alice is paid twice.
