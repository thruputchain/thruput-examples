# Compare the two prediction markets

From the repository root after [setup](../../../README.md#setup), run:

```sh
bash contracts/prediction-market/bench/run.sh
```

This runs the native comparison, builds the ERC20 and batch guests, then
starts an isolated local node for the gas measurement. The two measurements
answer different questions. Neither measures network throughput.

## Who gets scarce liquidity?

The [native comparison](compare.rs) funds each trader with 100,000,000
collateral atoms and gives both contracts that allowance. The two markets
have separate escrow. Each receives the same orders and resolves to No.

One Yes bid at 62 has room for 64 buyers at 38. All 65 buyers know which
bid to take. In the book, 64 fill in full and one keeps their tokens and
allowance. In the auction, all 65 get 64/65 of their order. A refund returns
tokens but does not restore the spent allowance. Both markets trade the
same volume.

## Why can volume differ?

Suppose the Yes limits are 70 and 35, and the No limits are also 70 and 35.
Each buyer wants one unit. Pairing each 70 with the opposite 35 gives two
trades. Matching the two 70s first leaves two 35s that cannot fund a pair.
The auction can also trade only one pair: no single price lets both 35s buy.

In the mixed run, 200 traders alternate sides and request 10,000 raw units
each. Seed 274 generates limits from 25 to 75. **The benchmark chooses the
book's matches off-chain.** It sees every bid and pairs the highest Yes with
the lowest compatible No, saving higher No bids for weaker Yes bids. Ties
use input order. It calls `cross` for each pair and cancels the unmatched bids
in the next block.

This strategy maximizes volume for these equal-sized orders. It trades 89
displayed pairs at several prices. The auction finds one price on-chain and
trades 47. The difference depends on the matching strategy and the orders.
The transaction counts exclude the work of finding matches off-chain.

| Workload | Market | Committed / attempted orders | Positive fills | Raw pairs | Yes price | Transactions |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 64/65, raw units | Book | 65/66 | 65 | 64 | 62 | 66 |
| | Batch | 66/66 | 66 | 64 | 62 | 133 |
| 64/65, displayed shares | Book | 65/66 | 65 | 640,000 | 62 | 66 |
| | Batch | 66/66 | 66 | 640,000 | 62 | 133 |
| Mixed | Book | 200/200 | 178 | 890,000 | 28–75 | 311 |
| | Batch | 200/200 | 95 | 470,000 | 47 | 401 |

Count attempted transactions through usable positions, including exclusions,
cancellations, clearing and settlement. Exclude setup, reads, resolution and
redemption for both. No retries. The mixed book
leaves 110,000 units unmatched on each side; the batch leaves 530,000.

Relative to deployment of the auction, orders enter at height +3. Book
fills commit at +4. Window 0 closes at +5, when clearing commits. All
settlements commit at +6. These are simulated block heights.

| Workload | Market | Peak escrow | Refunds including cancellations | Left after redemption |
| --- | --- | ---: | ---: | ---: |
| Raw units | Book | 6,400 | 0 | 0 |
| | Batch | 6,438 | 0 | 3 |
| Displayed shares | Book | 64,000,000 | 0 | 0 |
| | Batch | 64,380,000 | 379,990 | 35 |
| Mixed | Book | 97,820,000 | 8,820,000 | 0 |
| | Batch | 97,820,000 | 50,820,000 | 0 |

All amounts in this table are collateral atoms.

## What does a dense auction cost?

The [devnode test](gas.rs) submits 199 transactions from one funded account
in one block. Each of the 198 price levels receives one order, doubled at
tick 50. An extra No order at 50 gives a 2/3 fill ratio. The unit is `2^100`
so settlement must multiply beyond 128 bits. The test checks receipt data
for every submission, the clearing and a fractional settlement.

Measured with CLI 0.50.0-rc.1, SDK 0.68.0-rc.3 and devnode 0.1.38-rc.4:

| Transaction | Receipt gas |
| --- | ---: |
| Submit the larger No order at 50 | 210,927 |
| Clear all 198 levels | 7,713,281 |
| Settle that order | 175,204 |

The clearing fit the testkit's 10M transaction budget and the guest's
64 KiB memory. The encoded result was 34 bytes. Each contract received
100,000,000 native units at deployment. The market's free balance fell by
4,866,290 during submission. This measures storage deposits, not minimum
funding: the node can reserve more during block admission. Gas measures
computation, not a token fee.
