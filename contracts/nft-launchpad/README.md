# NFT launchpad

A creator sells 64 NFTs from one ERC721 collection. Buyers choose Standard
or Gold, pay in ERC20 tokens, and receive an NFT in the same transaction.
The [launchpad](src/implementation.rs) also tracks ownership and transfers
after the sale ends.

## Run the example

After [setup](../../README.md#setup), run these commands from the repository root:

```sh
cargo test -p nft-launchpad --locked
thruput test -p nft-launchpad --no-capture
```

Expect nine native tests and ten RV32 tests. Cargo skips the RV32 tests and
the larger Mint Rush by default. Both suites use the native [ERC20](../erc20/README.md)
example and the default storage costs. Neither needs a node.

## Launch a collection

Deploy one contract per collection. Call `initialize(config, editions, allowlist)`
in the same transaction. The first caller fixes the terms.
`Launched` identifies the creator and the emitting contract.

- **Editions:** Set a name, metadata URI, and cap for each of 1 to 16 editions.
  All tokens in an edition share its URI. In this sale, Standard has a cap
  of 64 and Gold has a cap of eight. Edition caps must add up to at least
  the collection supply, but they reserve no stock. Standard alone can sell
  out the collection.
- **Schedule:** Set the public opening and closing times in Unix seconds.
  An optional presale opens earlier for 1 to 128 listed addresses. Otherwise,
  pass an empty list. Each phase includes its opening second. The sale ends
  at `closes_at`.
- **Payment:** Choose a trusted ERC20 that transfers the exact amount and
  a treasury to receive it. Each phase has one price for all editions.
- **Storage:** Fund the creator and both contracts with native tokens for
  storage. The launchpad writes ownership records. The ERC20 writes balances
  and allowances. See `funded_contracts` in the [fixture](tests/common/mod.rs)
  for how to fund the predicted addresses before deployment.

## Buy and transfer an NFT

Follow Alice in the [lifecycle test](tests/common/mod.rs):

1. Read `phase()` and `eligible(wallet)` to check access. Choose an edition
   from `0..edition_count()` and check `remaining()` and `edition_remaining(edition)`.
2. Pick a slot below the current wallet limit. An app can start at zero and
   take the first slot where `token(token_id(wallet, slot))` returns `None`.
   Use distinct slots for concurrent orders.
3. Give the launchpad an ERC20 allowance and call `mint(edition, slot, max_price)`.
   Alice pays 50 atoms directly to the treasury during the presale. If her
   order arrives after the price rises to 100, a maximum of 50 stops the purchase.
   A successful mint emits the ERC721 mint event and `Purchased`, indexed
   by buyer and edition.
4. Alice transfers her Gold NFT. Her address has still spent slot 0. When
   the public limit rises to three, she can use slots 1 and 2. The limit
   counts purchases per address across all editions, regardless of holdings.

`transfer_from` clears the token's approval. Use `safe_transfer_from` to
require the recipient's ERC721 receiver hook. An operator can still transfer
in the block where the owner revokes its approval: separate transactions
read the same block-start snapshot.

## Which purchases can commit together?

The executor checks each transaction's combined changes at commit.

| State | Write rule |
| --- | --- |
| Collection and edition stock | Decrease two `Balance` values by one. Both must stay nonnegative. |
| Ownership | Write one exclusive record keyed by the hash of `(collection, buyer, slot)`. Two orders for the same slot conflict, even across editions. |
| NFT holdings | Add or subtract a `Balance` delta per owner. Distinct NFTs can move between the same two wallets together. |
| Payment | Spend the buyer's allowance, debit the buyer, and credit the shared treasury with a mergeable delta. |

In [shared_allowance](tests/common/sale.rs), Alice has 200 atoms but approves
only 100. She orders Gold and Standard in separate slots at 100 each. Both
orders can execute, but only one can commit. The other leaves its slot and
stock available and takes no payment.

## Run Mint Rush

```sh
cargo test -p nft-launchpad --locked --test test competing_editions -- --nocapture
cargo test -p nft-launchpad --locked --test test mint_rush -- --ignored --nocapture
```

The first [test](tests/common/mod.rs) runs the same 80 orders on three fresh
collections. Sixteen buyers want Gold. In the first run only, the test adds
an exclusive write to a shared next-token counter in every transaction.

| Commit order | Committed | Gold sold | Treasury atoms |
| --- | ---: | ---: | ---: |
| Gold first, with the shared counter | 1 | 1 | 100 |
| Gold first | 64 | 8 | 6,400 |
| Standard first | 64 | 0 | 6,400 |

The second command runs two larger sales. Of 1,500 Standard orders, 1,000
commit at the collection cap. Of 500 Gold orders, 50 commit at the edition
cap. The test checks each buyer's NFT, payment balance, and allowance.
These results show which writes fit together, not network throughput.

## Try a change

In `contention`, put four Gold orders first, then all Standard orders, then
the other Gold orders. Predict both edition balances and the treasury payment.
Run the test and check your prediction.
