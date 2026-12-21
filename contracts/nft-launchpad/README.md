# NFT launchpad

Eighty wallets try to buy 64 NFTs in one block. Sixteen ask for Gold, but
the creator capped Gold at eight. Can the collection sell out without a shared
next-token counter? Does Gold always sell out?

## Run Mint Rush

After [setup](../../README.md#setup), run these commands from the repository root:

```sh
cargo test -p nft-launchpad --locked --test test competing_editions -- --nocapture
cargo test -p nft-launchpad --locked --test test mint_rush -- --ignored --nocapture
```

The first test submits the same 80 orders to three fresh collections.
Each order pays 100 ERC20 atoms to one treasury.

| Commit order | Committed | Gold sold | Treasury receives |
| --- | ---: | ---: | ---: |
| Gold first, with a shared exclusive counter | 1 | 1 | 100 |
| Gold first | 64 | 8 | 6,400 |
| Standard first | 64 | 0 | 6,400 |

The [test](tests/common/mod.rs) adds the counter only in the first run. It
writes the same exclusive key in every purchase transaction. Only one can
commit, even though all buyers want different tokens.

The second command runs two larger sales. Of 1,500 Standard orders, 1,000
commit at the collection cap. Of 500 Gold orders, 50 commit at the edition
cap. The test checks each buyer's NFT, payment balance, and allowance after
the block. These numbers show which writes the executor can commit together.
They do not measure network throughput or guarantee a fair order.

## Follow a purchase

1. Deploy one [launchpad](src/implementation.rs) per collection and call
   `initialize(config, editions, allowlist)` in the same transaction. The
   first caller fixes all terms. Set a trusted, exact-transfer ERC20, a
   treasury, and 1 to 16 editions. Each edition has a name, a metadata URI,
   and a supply cap. Fund the contracts for storage on a live network.
2. Read `phase()` and `eligible(wallet)`. Times are Unix seconds. Each phase
   includes its opening second. The sale excludes `closes_at`. A presale
   requires an allowlist of up to 128 addresses. For a public-only sale, set
   `presale` to `None` and pass an empty list.
3. Choose an edition from `0..edition_count()`. Check both `remaining()` and
   `edition_remaining(edition)`. Edition caps must add up to at least the collection
   supply. A cap does not reserve stock: Standard can take the last NFT even
   if Gold has room left.
4. Choose an unused slot below the current wallet limit. For example, if Alice
   used slot 0 in the presale and the public limit is three, she can use slots
   1 and 2. `token(token_id(alice, 0))` still returns a record after she
   transfers the NFT. The limit counts purchases across all editions, not
   current holdings.
5. Give the launchpad an [ERC20 allowance](../erc20/README.md) and call
   `mint(edition, slot, max_price)`. The caller pays the current phase price
   directly to the treasury. If a presale quote expires and the public price
   exceeds `max_price`, the call fails.

`Launched` identifies the creator and collection through the creator topic
and emitting address. Each mint emits the ERC721 mint event and `Purchased`,
indexed by buyer and edition. The token ID links the purchase to later
transfers. All tokens in an edition share its URI.

## Why the mints fit together

Transactions read the same block snapshot. The executor checks their combined
changes at commit.

| State | Write rule |
| --- | --- |
| Collection and edition stock | Decrease two `Balance` values by one. Both must stay nonnegative. |
| Token owner and edition | Write one exclusive record keyed by the hash of `(collection, buyer, slot)`. Two requests for the same slot conflict, even for different editions. |
| NFT holdings | Add or subtract a `Balance` delta per owner. Distinct tokens can move between the same two wallets together. |
| Payment | The ERC20 spends the buyer's allowance, debits the buyer, and credits the shared treasury with a mergeable delta. |

If stock is already zero, `mint` throws `SoldOut` or `EditionSoldOut`.
If two transactions see the last item, both can finish execution but only
one can commit. An excluded transaction spends no slot, money, or allowance.
The [sale tests](tests/common/sale.rs) also show how a failed ERC20 debit
rolls back the mint.

## Run all checks for this example

```sh
cargo test -p nft-launchpad --locked
thruput test -p nft-launchpad --no-capture
```

Expect eight native tests and nine RV32 tests. Cargo skips the guest tests
and the larger Mint Rush by default. Both suites use the native ERC20 example
and disable storage costs. Neither needs a node.

## Try a change

In `contention`, put four Gold orders first, then all Standard orders, then
the other Gold orders. Predict the two edition balances and treasury payment.
Run the test and check your prediction.
