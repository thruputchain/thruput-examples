# A binary prediction market with frequent batch auctions

Each buyer deposits the most they will spend. After a fixed number of
blocks, anyone can clear the window. The contract reads two sets of 99
price levels, even if thousands of orders share one price. Each order can
then settle in a separate transaction.

Run from the repository root after [setup](../../../README.md#setup):

```sh
cargo test -p prediction-market-batch --locked
thruput test -p prediction-market-batch --no-capture
```

The [shared scenarios](tests/common/mod.rs) run against the native contract
and the RV32 guest with the native [ERC20](../../erc20). The
[benchmark](../bench/README.md) also runs a dense auction on a local node.

## Follow one order

Deploy and initialize the [market](src/market.rs) together. Set a question,
an exact-transfer, non-reentrant ERC20, a resolver, a window length in blocks,
a close height and a later resolution deadline. Grant the market an allowance.

Assume six-decimal collateral. A winning raw unit pays 100 atoms. To display
one share as a claim on one token, use 10,000 raw units per share. A buyer can
request as little as one raw unit. For example, 0.9999 shares means 9,999 units.

1. In window 0, Alice calls `submit(0, Yes, 62, 640_000)`. Each of 65 other
   traders calls `submit(0, No, 38, 10_000)`. Each No buyer deposits 380,000 atoms.
   Keep the returned order ID. A delayed call naming a closed window fails.
2. Once the window ends, anyone calls `clear(0)`. The result is 640,000
   pairs at 62/38. No demand is 650,000 units, so the fill ratio is 64/65.
3. After clearing commits, anyone calls `settle(&id)`. Each No buyer gets
   5,846 atoms back and a position of exactly 64/65 of a displayed share.
   The receipt reports the ratio. `claim(&owner, outcome)` reports the
   owner's accumulated payout in atoms: 984,615 for No, 0 for Yes or
   492,307 for Void in this example.
4. Once the outcome is known, the owner calls `redeem()`. It consumes all
   three alternatives and pays only the one that occurred. A later
   settlement can add new claims for another redemption.

Only the owner can `cancel(&id)`, in the order's own window, for a full
refund. Neither a cancellation nor a settlement restores the spent allowance.
Orders do not roll over. There is no resale. One account can bid on both sides.

## How the price is set

The [engine](src/engine.rs) adds up quantities from the highest bid down.
For every Yes tick `p` from 1 to 99, count Yes bids at or above `p` and No
bids at or above `100 - p`. The smaller quantity is the number of pairs
that can trade. Take the largest such volume across all ticks.

Keep the prices where every strictly better bid can fill. Take the midpoint
of that range, rounding the Yes price up. Equal quantities at 62 and 43
allow a Yes price of 57 through 62, so they trade at 60/40. A nonempty
uncrossed book has no price and all orders get full refunds.

Better bids fill in full. Worse bids get nothing and pay nothing. At most
one side has excess demand at the chosen price. Divide what remains after
better bids by the quantity at that tick. This ratio can be zero.

## Why round cash instead of shares?

If 65 orders for one **raw** unit each compete for 64, rounding down each
fill would give everyone zero. Instead keep the fraction until pricing the
cash flows. Let `x` be the exact fill, `p` the side price and `E` the deposit.
For an outcome paying `d` atoms per unit, the total return is:

```text
return(d) = E + floor((d - p) × x)
refund    = return(0)
win claim = return(100) - refund
void claim = return(50) - refund
```

The SDK multiplies before division with a wider intermediate. Floor rounds
negative values toward minus infinity. The refund is safe to pay immediately
because it is the smallest possible return. Store the two possible extra
payments as additive balances. This avoids adding fractions with different
denominators across windows.

Both sides fill the same exact quantity. Each pair costs and pays 100 atoms
before rounding, including a Void that pays 50 on each side. Flooring each
total return leaves enough for all pending refunds and winners in any order.
Each order loses less than one atom to rounding. With `m` orders at a
partially filled level, at most `m - 1` atoms remain in the contract after
all redemptions. There is no sweep. The worked example leaves 10 on Yes,
35 on No or 55 on Void.

The charge never exceeds escrow, but it can exceed the exact cost at the
limit by less than one atom. An extremely small winning fill can break even:
at tick 99, a fill of 1/1,000 of one raw unit costs one atom and wins one atom.

## What runs concurrently?

- [UniqueIds](../../swap/unique-ids) separates submissions. Each order adds
  to one `Balance`. Transactions can still compete for funding or allowance.
- If the market starts at 10 with length 4 and closes at 19, the windows are
  `[10,14)`, `[14,18)` and `[18,19)`. Block 14 can clear window 0 and take
  bids for window 1. Separate transactions see the preceding committed state.
- The clearing is immutable. An exclusive deletion prevents two settlements
  from paying the same order. Settlement reads no other order.
- The resolver can decide from close until the deadline, exclusive. Silence
  means Void at the deadline. Clearing and settlement can happen even after
  resolution. Someone still needs to send those transactions.

[SPEEDEX](../../speedex/README.md) also separates aggregate price discovery
from individual settlement. Here complementary prices replace multi-asset
price discovery, and the only future use of a position is redemption.

## Assumptions and limits

- Use test assets, a trusted resolver and an exact-transfer ERC20 without callbacks.
- The market funds storage for each order. Many small orders can exhaust that
  funding. Settlement removes the order, but the market keeps each clearing
  record and up to 198 price levels per window so you can inspect past auctions.
  Budget for the market's lifetime.
- Once a window closes, buyers cannot cancel. Even after resolution or Void,
  escrow stays locked until someone clears the window and settles the orders.
  Clearing needs storage for the result and enough gas to scan the grid. See
  the [dense auction measurement](../bench/README.md#what-does-a-dense-auction-cost).
