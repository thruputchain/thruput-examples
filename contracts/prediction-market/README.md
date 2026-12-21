# Binary prediction markets

Can a contract find the price and allocate trades on-chain while traders
submit orders concurrently? These two contracts run the same market:
**Will the home team win in regulation?** One Yes and one No together cost
100 atoms. The winning side receives 100. If the result is Void, each gets 50.

In the [order book](orderbook/README.md), Alice posts a Yes bid at 62. Bob
can buy No at 38 by calling `buy` against Alice's bid. If Bob posts a No bid
instead, both orders can sit unmatched until someone calls `cross`. The
caller selects the pair. The contract checks the limits and prices the trade.

In the [batch auction](batch/README.md), Alice and Bob each submit a side,
limit and quantity. After the window closes, anyone can call `clear`. The
contract sets the price and allocation rule on-chain. Anyone can then call
`settle` for an order, but the caller cannot choose its fill or recipient.

## Who gets the last No?

Alice wants 64 Yes at 62 each. Sixty-five buyers each want one No at 38.

| | [Explicit order book](orderbook/README.md) | [Batch auction](batch/README.md) |
| --- | --- | --- |
| Shared write | Spend remaining bid capacity | Add demand to a price level |
| Result for the 65 buyers | 64 buy one each, one transaction cannot commit | All 65 can commit and each fills 64/65 |
| Price | Per trade | One price per side per window |
| Position available | When the fill commits | When the order settles after clearing |
| Other uses | Resale, split and merge | New positions only |

```text
Book:    maker deposits → buyer fills a bid → both receive shares
Batch:   buyers deposit → window ends → anyone clears → anyone settles
                                                        ↓
                                            owner gets refund and claims
Both:    resolver decides the outcome → owners redeem from escrow
```

Both contracts use `Balance`. In the book, concurrent fills subtract from
one bid and must fit its remaining quantity. In the auction, submissions
add to the demand at each price. Clearing reads 99 levels per side regardless
of the number of orders. Settlement uses the saved result and one order,
so separate orders can settle concurrently. Submission, storage and
settlement still grow with the number of orders.

Both examples use test assets, a trusted ERC20 and a trusted resolver.

The [comparison](bench/README.md) also runs a market where bilateral trades
can fill more volume. For a multi-asset auction with the same separation of
submission, clearing and settlement, see [SPEEDEX](../speedex/README.md).
