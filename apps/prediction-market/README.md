# Prediction markets

Create a Yes or No question and share its link. The [batch
market](../../contracts/prediction-market/batch/README.md) combines bids
by price, clears each batch at one pair of prices, and settles orders
independently. Each winning share pays one native test token.

## Run locally

Complete [root setup](../../README.md#setup) and run `npm ci`. Start a node:

```sh
thruput node --port 9545 --block-driver interval --block-interval-ms 1000 --json
```

Interval mode advances one block per second even when nobody trades. In the
default instant mode, waiting does not advance the chain. From another terminal:

```sh
npm run setup:local --workspace apps/prediction-market
npm run dev --workspace apps/prediction-market
```

Setup builds the guest and bindings together, reads the network ID, and writes
`.env.local`. On a fresh node it uses a disposable faucet account to fund the
native token contract with one token for allowance storage. It saves no key.
To change networks, move the old environment file first.

Open <http://127.0.0.1:5178/>. Connect a [Thruput
wallet](https://www.thruput.network/docs/tools/wallets/) on the same network.
Request native test tokens for two accounts. Keep some balance free to send
transactions.

## Try one auction

1. As Alice, create “Will my next coin toss land heads?” Keep the default
   120 blocks to trade and another 120 to resolve. Confirm in the wallet.
2. Choose **Yes**, enter **6.20** native tokens and use **Edit** to set the
   maximum price to **0.62**. Alice requests 10 shares. Copy the
   market link for Bob or switch accounts in the wallet.
3. As Bob, choose **No** and enter **2.58** native tokens at **0.43** for 6 shares.
   Either owner can cancel their own order before the batch ends.
4. After close, toss the coin. As Alice, resolve Yes or No. The same wallet
   transaction clears the final auction if it has orders and needs clearing.
   The contract matches six pairs at 0.62 Yes and 0.38 No.
5. Click **Collect** with each account. Alice gets 2.48 back for four
   unfilled shares. Bob gets 0.30 back because he paid less than his limit.
   The winner also receives six tokens. If nobody bid against Alice, she
   clicks **Get refund** for the full deposit instead.

If Alice chooses Void or misses the deadline, each gets three tokens plus
any refund. If the auction is still uncleared (for example, after an automatic
Void), the first transaction clears and settles. Collect any payout afterwards.
The app groups up to eight orders per auction at a time. It skips redemption
when nothing filled because the contract would reject the entire transaction.

New markets use one auction at close. The app rounds the requested quantity
down to the nearest 0.00001 share and shows the deposit if it differs from
the amount entered. The payout includes the stake and assumes a full match
at the displayed price.

The first order starts at 0.50 native tokens per share unless you edit it. With one side funded,
the other side defaults to the price that would match the best bid.
When bids overlap, [the preview](src/auction.ts) uses the contract's
clearing rule. The price can change before close. Entering an amount holds
the suggested price for that order.

The card shows each side's share of committed funds. The chart tracks
deposits less cancellations by block. Neither measures the probability
of an outcome. If the latest 100 order events do not cover the auction,
the app reads the contract's price levels instead and omits the chart.

## How it works

- [The grid](src/routes.tsx) looks for native transfers equal to the app's
  deployment funding, then checks the recipient's contract code hash.
  It reads 100 transfers per page, newest first. Shared links also work for
  markets outside the node's event history or funded with a different amount.
- [Create](src/create.tsx) funds, deploys, and initializes a market in one
  wallet transaction. The creator is the trusted resolver.
- [Contract calls](src/contracts/market.ts) adjust the native allowance by
  the deposit and submit the order atomically. A token is 10,000,000 atoms.
  A displayed share is 100,000 raw units, each worth 100 atoms on a win.
- [The market page](src/detail.tsx) checks the wallet's atomic call limit
  and the unlocked balance before signing. An order needs 0.4 native tokens
  of scheduling capacity. This is not a fee or an addition to the deposit.
- [Order receipts](src/records.ts) use the settlement event for exact amounts.
  The app shows final profit or loss only when the contract has no payout
  left to collect and redemptions match the amount due from settlements.
  Clearing sets prices. Resolution decides the outcome.

The contract uses its native balance for both storage and escrow. Creation
funds deployment plus one extra token for a small example. The reserve is
not a refundable stake. There is no on-chain order cap or isolated reserve.
Enough small orders or batches can lock funds needed for refunds or payouts.
If storage is exhausted, fund the market address with additional native
tokens. Check the original transaction hash before sending another call.

## Railway

Use the [gateway settings](../gateway/README.md) with service name
`prediction-market`, build-time `APP_BASE_PATH=/prediction-market/`, and
runtime `THRUPUT_RPC_URL` and `VITE_THRUPUT_NETWORK_ID` set to the shared
network's HTTPS RPC URL and base58 network hash. `VITE_EXPLORER_URL` is
optional. For standalone hosting, build with `/` as the base path.

```sh
npm run build --workspace apps/prediction-market
npm run start --workspace apps/prediction-market
```

The server serves public settings, static files, and read-only RPC. The
wallet submits writes. No server key, volume, or setup transaction is needed
on a network with a funded native contract. Use the same artifact and
bindings across deployments: the app checks the deployed code hash.

## Checks

```sh
npm test --workspace apps/prediction-market
npm run test:live --workspace apps/prediction-market
npm run test:browser --workspace apps/prediction-market
```

The live and browser checks start isolated nodes using `thruput` on `PATH`.
The browser check uses `CHROMIUM_PATH` or `/usr/bin/chromium` and a test
wallet provider with two funded accounts.

## What this example leaves out

No permanent indexer, resale, or oracle. Markets are public. The browser
remembers visited markets by network and order IDs by account. On a new
browser the app restores orders and receipts from the last 100 market events.
If history is incomplete, import an outstanding order by ID or use the
submission hash while the node keeps its receipt.
An absent order alone cannot tell you if it was cancelled or settled.
