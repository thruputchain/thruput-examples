# Jukebox: a subscription whose fake plays spend only the faker's money

A music subscription that pays each listener's fee to the artists *that listener*
played, and to no one else.

Most streaming services pool every subscriber's fee and split the pool by each
artist's share of all plays ("pro-rata"). Then a play is worth a slice of
everyone's money. A click farm that pays for a few accounts and streams its own
songs all month takes a share of the whole pool, far more than its fees. A light
listener's fee goes mostly to what heavy listeners play.

Jukebox pays the other way ("user-centric"). When a period is over, each
listener's fee is split among the artists they played, in proportion to their
plays. A farm that pays three fees gets back exactly three fees, however much it
plays. A listener who played nothing gets their fee back.

In the tests, 20 fans each pay 1,000 and play 600 songs by four bands, and a
farm of three accounts plays its artist's songs all month: 86,400 plays an
account, one every 30 seconds. Both splits come out of the same on-chain counts:

|  | Pooled (pro-rata) | Jukebox (user-centric) |
| --- | --- | --- |
| The farm, which paid 3,000 | 21,982 | 3,000 |
| Each band, played 3,000 times | 254 | about 5,000 |

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Run

Complete the [setup](../../README.md#setup).
From the repo root, without a node or npm:

```sh
cargo test -p jukebox --locked
```

Expected: **17 tests pass**, and 3 RV32 tests are ignored. The expected
exceptions can appear in the test output; the final result is what determines
success.

To run the same scenarios on the RV32 artifact, under the guest's gas meter,
with the [CLI](../../README.md#setup):

```sh
thruput test -p jukebox -- --nocapture
```

Expected: **3 tests pass**, and the largest calls print their gas. A renewal
that settles a full ledger of 24 artists is the largest, at about 280,000.

## Read

1. [`split.rs`](src/split.rs): how one fee is divided among the artists a
   listener played. Rounding the running total, not each share, makes the parts
   add up to exactly the fee.
2. [`implementation.rs`](src/implementation.rs): `subscribe`, `play`, `settle`
   and `withdraw`, and the comment on each write that says whether it merges or
   locks.
3. [`tests/test.rs`](tests/test.rs): the farm, a crowd in one block, every lock
   refused at commit, the limits, and random operations that keep the jukebox
   holding exactly what it owes.

## How it works

- **Subscribe.** A listener pays the period's fee, on an allowance. They get a
  ledger for the period: one stored value, keyed by the listener.
- **Play.** The listener records plays: an artist's address and a count. The
  ledger keeps up to 24 artists and up to `max_plays` plays in all.
- **Settle.** Once the period is over, anyone settles the ledger: the artists in
  it are credited their part of the fee, and the ledger is deleted. A listener
  who renews settles their last ledger in the same call, so a crowd that renews
  each month pays its artists with no one cranking.
- **Withdraw.** An artist takes everything credited to them.

The jukebox also counts, per period, every fee paid, every play, and each
artist's plays. No payment reads those counts. `tally(period, artist)` uses them
to show what the pooled split would have paid, beside what listeners have paid.

## Why it is a Thruput example

**Plays and payouts merge.** A hit's play count is a hot counter on most chains:
every listener in a block writes it. Here it is a `Balance` that plays only
`lazy_increase`, and the runtime adds up a block's increases. Each artist's
earnings are the same: 64 settlements pay one artist in one block, next to that
artist's withdrawal, and nothing conflicts (`a_crowd_pays_one_artist_in_one_block`).

**Locks only where a merge would double-count.** Identical writes to one key
merge, and that is wrong in three places:

| Write | Why it is exclusive | Test |
| --- | --- | --- |
| The ledger, in `play` | Two identical plays in one block would write identical ledgers. They would merge and count once in the ledger, but twice in the totals. | `a_listeners_plays_go_one_a_block` |
| The ledger, in `subscribe` | Two subscriptions in one block would write the same empty ledger. Both fees would be taken, and only one paid out. | `a_period_is_paid_for_once` |
| The ledger's delete, in `settle` | Two settlements in one block would both delete it. The deletes would merge, and both would credit its artists. | `a_ledger_is_settled_once` |

Making any of the three an ordinary write fails the test beside it. A listener
is one person, so one write a block to their own ledger costs nothing.

## Incentives, limits and DoS

| Concern | Design | Test |
| --- | --- | --- |
| A click farm | Each account's plays split only that account's fee | `a_click_farm_gets_back_only_its_own_fees` |
| Light listeners paying for heavy listeners' artists | Each fee follows its own listener | `a_fee_follows_its_listener` |
| A settlement too large to run | At most 24 artists a ledger, so a settlement makes at most 24 credits: about 195,000 gas | `guest_costs` |
| A ledger past the 1 KiB limit on a stored value | A full ledger of 24 artists encodes in 795 bytes | `a_listener_plays_at_most_max_artists_a_period` |
| Play counts that overflow | At most `max_plays` a ledger, checked before adding | `a_listener_plays_at_most_max_plays_a_period` |
| Storage that grows without bound | A fee buys one ledger, deleted when settled, and at most 24 entries in the period's counts | |
| Paying out a fee twice, or less or more than it | Exclusive ledger writes; the parts of a split add up to the fee | `a_ledger_is_settled_once`, `tests/split.rs` |
| Withdrawing twice in one block | Each takes the whole balance; the runtime commits one | `earnings_are_withdrawn_once` |
| Funds that go missing | The jukebox always holds every artist's earnings plus a fee for every open ledger | `the_jukebox_holds_what_it_owes` |
| A ledger nobody settles | Anyone can settle it, and the artists in it are owed | `a_ledger_settles_once_its_period_is_over` |

## What it does not do

- **It believes listeners about their own plays.** That is safe for everyone
  else's money, which is the point: a listener can only steer their own fee. It
  also means a listener can "play" their own address and pay their fee back to
  themselves, as if they had played nothing. A real service would have its
  player report plays, or keep a platform's cut that no play returns.
- **Plays are public.** Every listener's ledger is on chain.
- **The pooled split is only a view.** It is there for comparison, and is
  complete once every ledger in the period is settled.
- **A subscription covers one whole period.** A listener who joins on the
  period's last day pays the full fee.

## Try a change

Take a platform's cut. Give `Config` a `cut_bps` and a `platform` address. In
`subscribe`, credit `fee * cut_bps / 10_000` to the platform's earnings, and in
`pay_out`, split or refund only the rest of the fee. Then the farm in
`a_click_farm_gets_back_only_its_own_fees` loses money: rerun it and expect
`farm.paid` to fall by the cut, three times over.
