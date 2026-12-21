# A binary prediction market with an explicit order book

Alice bids 62 atoms each for 64 Yes shares. Sixty-five people each try
to buy one No share for 38 atoms. Every buyer sees the same 64 available.
How many fills can commit, and what happens to the last buyer's money?

Compare the [batch auction](../batch/README.md), which divides the same 64
shares proportionally using the approach from [SPEEDEX](../../speedex/README.md).

Run from the repository root after [setup](../../../README.md#setup).

```sh
cargo test -p prediction-market-orderbook --locked --test test concurrent_fills -- --nocapture
cargo test -p prediction-market-orderbook --locked
thruput test -p prediction-market-orderbook --no-capture
```

The first command checks both commit orders. In each run 64 fills commit.
The excluded buyer keeps their 38 atoms and their allowance. The market
holds 6,400 atoms backing 64 Yes and 64 No shares. Reversing the order
changes which buyer is excluded. This measures contention in the executor.
It says nothing about network throughput or fair ordering.

Cargo runs the [native tests](tests/test.rs) and skips the three guest
scenarios. The last command builds the market for RV32 and runs the
[lifecycle, crossing and contention scenarios](tests/common/mod.rs)
against that artifact. Both suites use the native [ERC20](../../erc20)
example as collateral. No node or live feed is needed.

## Follow one trade

Deploy one [market](src/market.rs) per question. Call `initialize` in the
deployment transaction to fix the question and its rules, collateral token,
resolver, closing height and resolution deadline. Each trader grants the
market an ERC20 allowance before it pulls tokens. Prices are whole token
atoms from 1 through 99. Quantities count whole shares.

1. Alice calls `post(Yes, 62, 10)`. The market pulls 620 atoms. Her
   remaining quantity and the total depth at Yes 62 both rise by ten.
2. In the next block Bob calls `buy(bid, 6)` with Alice's Yes bid. He
   pays 228 atoms. Alice receives six Yes and Bob six No. No seller had
   to own either share beforehand.
3. Carol posts a No bid at 41 for three shares. Once it commits, Bob
   calls `sell` against it. Carol receives three of Bob's shares and Bob
   receives 123 atoms. Six pairs still exist.
4. At close the resolver calls `resolve(No)`. After that commits, Bob
   and Carol each call `redeem()` for 300 atoms. Alice redeems for zero
   and cancels the rest of her bid for 248 atoms. Escrow is empty.

An alternative is to `split` 100 atoms into one Yes and one No. Whoever
holds both can `merge` them for 100 atoms, including while waiting for
resolution. Shares live in this contract's ledger.

## Who matches the orders?

A bid is keyed by maker, side and limit price. Repeated posts add to the
same bid. Read `depth` for a price level and `remaining` for an individual
maker. An indexer can discover makers from committed `BidChanged` deltas.
A caller names the exact bid and quantity to trade. A request for more
than remains fails. A smaller request partially fills the bid.

Anyone can also call `cross` with a Yes bid and a No bid from different
makers whose prices sum to at least 100. For Yes 62 and No 43 the contract
returns two atoms per share to Yes and three to No, including the odd
atom. Each maker receives one share per pair and exactly 100 atoms stay
locked. There is no matching fee. `Trade` reports the first buyer's
side and execution price. When it creates a pair, the counterparty pays
the complement.

Order storage, execution and settlement are onchain. There is no privileged
matcher, automatic scan for the best price, time priority or guarantee of
execution. A client can select quotes using the book. Two crossing bids
may rest until a caller matches them.

## Which writes can merge?

If two buyers each read 64 and write 63 to a `Value`, the identical
writes can both commit, leaving 63 instead of 62. An exclusive write
allows only one transaction to update that bid per block. With `Balance`,
each buyer subtracts one and both debits count.

| State | Rule |
| --- | --- |
| One maker's bid | Fills and cancellations subtract from the same `Balance`. Their combined quantity must fit. |
| Price level | Every maker at that price adds or subtracts a delta. No transaction writes a replacement depth. |
| Shares and ERC20 | Each account and side has a separate balance. Many fills can credit the same maker. A rejected transaction leaves no shares, payment or allowance change behind. |
| Configuration and outcome | Exclusive writes allow one initialization and one resolution. The immutable closing height gates every trade. |

A newly posted bid becomes visible to other transactions in the next
block. A post in a separate transaction cannot rescue an overfill in the
current block. A successful contract call still needs a successful commit.

Before redemption, assuming no unsolicited transfers, check these invariants.

```text
total Yes shares = total No shares
collateral = 100 × total Yes shares + sum(price × remaining bid quantity)
```

After resolution replace the first term with the total unredeemed payouts.
Both invariants are exercised in the mixed price-level test.

## Resolution and assumptions

Trading and splitting end at `close`. Cancellations always return the
maker's unfilled escrow. The trusted resolver may select Yes, No or Void
from `close` inclusive until `deadline` exclusive. With no result by the
deadline, `outcome()` returns Void automatically. This needs no transaction
and emits no resolution event. A void pays 50 per share on both sides,
which can differ from a trader's purchase price. Redemption consumes both
balances, including losers.

This teaching example assumes an honest resolver and an exact-transfer,
non-reentrant collateral token. It omits disputes, fees, spam controls and
storage reclamation for zero balances. The market needs native tokens for
storage deposits. Use test assets only.

**Exercise.** Add a test in which one trader tries to sell the same shares
to two different makers in separate transactions in the same block.
Check the surviving bids, share balances and escrow in both commit orders.
