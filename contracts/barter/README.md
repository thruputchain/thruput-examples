# Barter: many-way swaps found by top trading cycles

A swap meet. Each trader brings one lot, an amount of some token, and ranks the
other lots they would rather have. When ranking closes, the round finds who gets
whose lot, all at once: Alice can get Bob's bread while Bob gets Carol's cheese
and Carol gets Alice's apples, though no two of them would have swapped with
each other. The rule is Gale's *top trading cycles*: everyone points at the
owner of their favourite lot still on the table, everyone on a cycle of pointers
takes the lot they point at and leaves, and the rest point again.

There are no prices and no money. Lots are anything held as a token: game items,
tickets, shares of a pool, small holdings nobody quotes a market for. It is the
indivisible-goods side of a batch exchange such as [Speedex](../speedex/README.md).

What makes the rule fit a public chain is that it cannot be gamed by ranking:

- **Nobody leaves worse off.** A trader only ever gets a lot they ranked, or
  their own back.
- **No lie pays.** Ranking what you want is at least as good as any other
  ranking, whatever everyone else ranks. So rankings can be public: a trader
  who has read every other ranking still has no better one to send.
- **Nothing is left on the table.** No other way of handing out the lots makes
  someone better off without making someone else worse off.

What makes it a Thruput example is what each step writes. Listing, ranking and
claiming write only the trader's own keys, plus a seat count that merges and a
queue whose inserts commute, so a crowd of traders lists, ranks and claims in
one block without conflict. The trade is the one step that reads the whole
table, and it is a single call: it reads every ranking, follows every pointer,
and writes every result, at about 50,000 gas a trader, in one transaction for
the largest round.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p barter --locked
```

Expected: **22 tests pass**, in two files.
[`tests/cycles.rs`](tests/cycles.rs) runs the algorithm on its own: a
three-way cycle, lots many traders want, cycles that open others, and a ring
of 255. Over random markets it checks the three properties above. Every trader
ends with exactly one lot, which they ranked or brought. No ranking a trader
could send instead of their true one gets them something they truly like
better. No other assignment makes someone better off for free.
[`tests/test.rs`](tests/test.rs) runs the contract.
Three traders swap round a cycle. Traders whose wants are gone keep their lots.
A crowd of 120 lists, ranks and claims in one block each, in either order, with
the same outcome. Listings past the last seat cannot commit. A trader lists
once, a claim pays once, even for a trader whose lot moved, and the round
trades once. Each step has its window. A
round nobody trades gives every lot back. Terms are checked. Under the
network's storage prices, bonds pay for every trader's storage, and claims
beyond the reserve wait for the next block. The largest round trades in one
call. Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the two RV32 artifacts the guest test loads, and
run it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p barter
thruput test -p barter
```

It runs the largest trade in the RV32 guest, whose memory is fixed: 256
traders, each ranking eight lots round a ring, so the trade follows one path
through all of them.

## How a round trades

From [the first test](tests/test.rs): three traders, three goods.

| Trader | Brings      | Ranks         | Gets        |
| ------ | ----------- | ------------- | ----------- |
| Alice  | 10 apples   | Bob's lot     | 20 bread    |
| Bob    | 20 bread    | Carol's lot   | 30 cheese   |
| Carol  | 30 cheese   | Alice's lot   | 10 apples   |

Alice points at Bob, Bob at Carol, Carol at Alice: a cycle, so each takes the
lot they point at. A trader whose favourite lot is gone points at their next
choice, and a trader with nothing left that they ranked points at themselves,
and keeps their own lot. A lot that several traders want goes to whichever of
them is on a cycle with its owner.

The trade is a pure function of the lots and the rankings, which nobody can
change once ranking closes. So it does not matter who calls `trade`, or when
before `trade_by`, or how the blocks before it were ordered. After the trade,
each trader claims what they got.

## Why it holds up

- **Steps do not conflict.** A listing writes the trader's lot, takes a seat
  with a decrease that merges with the block's other listings, and inserts the
  trader into a queue whose inserts commute. A ranking writes the trader's own
  ranking. A claim deletes one lot and the claiming trader's own entries.
  Nobody else's transaction touches any of it.
- **A trader lists once.** The lot is set with an exclusive lock, so a second
  listing in the same block conflicts. A plain write would not do: two writes
  of the same lot to one key merge, and the trader would escrow twice.
- **A claim pays once.** The trade writes every trader a record of whose lot
  they get, their own included, and the claim deletes that record with an
  exclusive lock. A second claim in the same block cannot commit; one in a
  later block finds no record. A missing record never means "your own lot",
  because a trader whose lot moved has left it here for someone else. Without
  a trade there are no records, and the claim deletes the trader's own lot
  exclusively instead.
- **Seats are scarce on purpose.** A round takes at most `max_traders` lots.
  The listing fee is what a seat costs, paid to the organizer and not refunded,
  so filling a round with junk lots to keep others out costs the squatter a fee
  per seat.
- **The trade fits one call.** It reads at most 256 traders and their
  rankings of at most eight. It allocates once: the traders, their rankings by
  index, and the algorithm's arrays, about 55 bytes a trader. The guest's
  allocator never frees, so that has to fit the guest's 64 KiB with the stack
  reserve. The RV32 test measured the bound between 448 and 512 traders. The
  cap of 256 leaves room for changes to the contract or the SDK. Rankings are
  read into fixed-size vectors, because reading 256 allocating ones would use
  that memory up.
- **Nothing can stay stuck.** If nobody trades by `trade_by`, nobody can, and
  every claim returns the trader's own lot. Trading needs `now < trade_by`, and
  returning lots needs `now >= trade_by` with no trade, so no block can do both.
- **Traders pay for their own storage.** A trader stores up to three items: a
  lot, a ranking and a record of whose lot they get. Storage is paid for out of
  the round's native tokens until it is deleted. The bond, refunded with the
  claim, makes the trader pay instead; `bond_needed` sizes it from the price of
  the largest item, a full ranking.
- **The reserve sets how many claims land in a block.** A claim's deletions
  give their deposits back only when it commits, so the bond it refunds comes
  out of tokens the round already holds. A round starts holding
  `reserve_needed(bond)`, eight bonds. In the test, a block takes at least six
  claims; the rest are refused and land in the next block.
- **The organizer has no power over a running round.** They set the terms and
  collect the fees. They cannot change, pause or end it.

What it does not protect against:

- **Tokens are trusted.** A lot is whatever its trader names, and ranking it
  means trusting its token. A token that will not transfer fails only the claim
  of whoever got it, who ranked it. A lot of the native token is refused,
  because the round's own native tokens pay for its storage.
- **Block producers choose what to include.** One can leave a ranking out of
  the last block of ranking, and the block's timepoint decides which block is
  last. Rank early, and change a ranking only if you have to.
- **Listings are final.** A trader cannot take a lot back before the round
  trades, but an empty ranking keeps it: the trader points at themselves, and
  is a cycle of one.
- **One lot each.** Bringing two lots takes two addresses, and each is a trader
  of its own.

## Use it

The organizer sends the contract's address the native tokens
[`reserve_needed`](src/implementation.rs) asks for, then deploys it and calls
`initialize(terms)` in one transaction. Set `bond` to at least
`bond_needed(item)`, where `item` is the network's storage price of a 260-byte
data item (`baseDataItemCost` plus 260 times `bytestringCostPerByte` in the
RPC's storage costs). A bond of zero leaves the round paying for every entry,
out of what it holds.

A trader grants the contract allowances on their lot's token and, for the fee
and the bond, on the native token. Then they call `list(lot)` before
`listing_end`, and `rank(wants)` as often as they like before `ranking_end`.
Once ranking closes, anyone calls `trade()`. After that, anyone calls
`claim(trader)` for each trader. `receives(trader)` shows whose lot a trader
gets before they claim it.

## Read

1. [`cycles.rs`](src/cycles.rs): top trading cycles over indices, with the path
   that is kept between cycles so that each trader is visited once.
2. [Implementation](src/implementation.rs): `list` for the seat, the exclusive
   lot and the queue; `trade` for reading the table into memory once; `claim`
   for the exclusive delete; `reserve_needed` and `bond_needed` for what a
   round and a trader fund.
3. [Algorithm tests](tests/cycles.rs): the properties, checked by brute force
   over small markets.
4. [Native tests](tests/test.rs): `env.transaction().build()` executes several
   transactions before any commits, which is how a test puts them in one block.
   `conflicts` shows why a transaction was left out.
5. [RV32 test](tests/test_rv32.rs): the largest trade, in the guest.

## Try a change

In `claim`, after the trade, replace `record.delete_exclusive()` with
`record.delete()` and rerun. `a_claim_pays_once` fails: both claims commit, and
Alice is paid twice, the second time out of Bob's lot.

In `list`, replace `set_exclusive(&lot)` with `set(&lot)` and rerun.
`a_trader_lists_once` fails: both listings commit, because identical writes
merge, and the trader escrows two lots under one key.
