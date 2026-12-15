# Ferry: a Bitcoin light client, and tokens sold for bitcoin with no bridge

A bridge between Bitcoin and another chain has a custodian: someone holds the
bitcoin, or a committee signs for it, and the bridge is as safe as they are. A
ferry needs no custodian. The seller wants bitcoin for their tokens, so the buyer
pays them on Bitcoin, directly, and the chain checks for itself that the
payment happened.

To check, the chain follows Bitcoin. The relay is a light client, the kind a
phone wallet runs. It keeps Bitcoin's block headers, checks each header's proof
of work, target and time as a full node does, and follows the chain with the
most work. A Merkle branch to a block on that chain proves a payment, and the
blocks on top of it say how deep it is.

The ferry is a market on top of the relay. A seller lists tokens, which the
ferry holds, for a price in satoshis paid to their Bitcoin address. A buyer
holds the offer for a while, with a deposit, and pays on Bitcoin. The payment
also carries a tag naming the offer and the buyer, in an `OP_RETURN` output.
Once it is as deep as the seller asked, anyone may show it, and the buyer gets
the tokens and the deposit back.

What makes it a Thruput example:

- **A day of headers in one call.** In a full batch, a header costs about 6,000
  gas: two SHA-256 host calls and two stored items. Bitcoin's 144 blocks a day
  take one call of 0.9 million gas, so whoever needs a proof can bring the relay
  up to date for it.
- **Relayers who race both land.** Two relayers who submit the same headers in
  one block write the same bytes, which merge. Batches that disagree conflict,
  and one lands.
- **Settlements in parallel.** A settlement reads the relay as its block began,
  and writes only its own offer and payment. Settlements of many offers share a
  block, and so does a batch of headers.
- **Holds that cannot both win.** Holding an offer writes its status
  exclusively, so of two buyers who hold one offer in one block, one lands.

Read [Counter](../counter/README.md), [Airdrop](../airdrop/README.md) and
[Canary](../canary/README.md) first.

## Read in this order

| Folder | Crate | What it does |
| --- | --- | --- |
| [`relay/src/bitcoin.rs`](relay/src/bitcoin.rs) | `ferry-relay` | Bitcoin's encodings: headers, compact targets, work, the retarget, the median time past, Merkle branches, and a transaction's outputs. Pure, and usable off chain. |
| [`relay/src/implementation.rs`](relay/src/implementation.rs) | `ferry-relay` | The light client: batches of headers, forks, and proofs. |
| [`ferry/src/implementation.rs`](ferry/src/implementation.rs) | `ferry` | The market: offers, holds, tags and settlements. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p ferry-relay -p ferry --locked
```

Expected: **52 tests pass**, and 3 RV32 tests are ignored.

[`relay/tests/bitcoin.rs`](relay/tests/bitcoin.rs) (12) checks the encodings
against Bitcoin itself. Blocks 0 to 5 link and meet their targets, the genesis
coinbase pays 50 bitcoin, and block 170's two transactions, the first payment
from one person to another among them, make its Merkle root. Compact targets
and the retarget match Bitcoin Core's test vectors, among them four retargets
from mainnet's history. Malformed transactions have no outputs, and neither has
one of 64 bytes.

[`relay/tests/test.rs`](relay/tests/test.rs) (21) runs the relay. From the
genesis block, under mainnet's rules, it takes Bitcoin's blocks 1 to 5 and
proves the genesis coinbase six deep. On test chains a miner in
[`relay/tests/common/mod.rs`](relay/tests/common/mod.rs) builds, it refuses a
header that misses its target, names another parent, carries another target, is
no later than the median time past, or is more than two hours ahead. The target
falls fourfold after a fast period and rises fourfold after a slow one, also
from a checkpoint in the middle of a period. A heavier branch reorganizes the
chain, a tie keeps the first branch seen, and a lighter branch stores nothing.
Each transaction of a block has a proof, and a replaced block proves no depth.
The same batch lands twice in one block, batches that disagree conflict, and a
proof shares a block with a batch. Relayers pay for what they store.

[`ferry/tests/test.rs`](ferry/tests/test.rs) (19) runs the market on a relay.
Alice holds Sam's offer, pays on Bitcoin, and takes the tokens once the payment
is six deep. A payment too shallow, too small, to another address, or without
the buyer's tag settles nothing. Whoever shows a payment, the tokens go to the
buyer its tag names, and one payment settles one offer. A hold keeps others out
until it runs out, after which the deposit goes to the seller, though a late
holder may still settle. A payment a reorganization replaced settles nothing.
Ten settlements share a block with a batch of headers, while two holds, or two
settlements, of one offer conflict. An offer must be sound, and callers pay for
what they store.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p ferry-relay
thruput build -p ferry
thruput test -p ferry-relay
thruput test -p ferry
```

They run, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| Submit one header | 0.17M |
| Submit Bitcoin's blocks 1 to 5 | 0.19M |
| Submit 144 headers, across a retarget | 0.89M |
| Submit 144 headers that replace 134 of the best chain | 1.59M |
| Prove a transaction with a branch of 15 levels | 0.13M |
| List an offer | 0.17M |
| Hold an offer | 0.20M |
| Settle with a payment of 166 bytes, 15 levels deep | 0.37M |
| Settle with a payment of 4,061 bytes, 97 inputs | 0.39M |

The relay's code is 35 KiB and the ferry's 41 KiB, of the chain's 64 KiB cap.
The largest batch and the largest payment fit in the guest's memory.

## The relay

### What a header must be

`submit` takes a batch of up to 144 headers that builds on a block of the best
chain. Each header must:

| Check | Bitcoin Core | Error |
| --- | --- | --- |
| Name the header before it | | `NotLinked`, or `UnknownParent` for the first |
| Carry the target its height has: its parent's, or, at a multiple of 2016, the retarget | `GetNextWorkRequired` | `WrongTarget` |
| Hash to at most that target | `CheckProofOfWork` | `InsufficientWork` |
| Have a time later than the median of the eleven blocks before it | `GetMedianTimePast` | `TooEarly` |
| Have a time at most two hours past the chain's clock | `MAX_FUTURE_BLOCK_TIME` | `TooFarAhead` |

The retarget scales the target by how long the last 2016 blocks took against
two weeks, by at most four either way, and never past the rules' limit. The
time checks keep a fork from claiming a slow period it did not take, which
would lower the target.

### Forks

The relay keeps the chain with the most work: the expected number of hashes
its blocks took. A batch must end with more work than the tip has, so a branch
that replaces part of the best chain comes whole, in one batch. The relay
stores nothing of a branch with less work: every header it stores was, when it
landed, on the chain with the most work it had seen. Of two branches with equal
work, the first seen stays.

The relay stores each block it checks under its hash, and the best chain's
block at each height. A block is on the best chain if it is the one at its
height, and its depth is the tip's height less its own, plus one.

### A checkpoint

The relay takes its first block on trust: a recent block of the chain to follow,
its height, the time its retarget period began, and the times of the ten blocks
before it. Those times are what the checks of the next blocks need from before
the checkpoint. The genesis block, with no blocks before it, is a checkpoint
too.

### A proof

`verify_tx(txid, proof)` returns how deep a transaction is: zero if its block is
not on the best chain. The proof names the block, and gives the Merkle branch
from the transaction to the block's root and the transaction's position, whose
bits say, level by level, which side the hash so far is on.

## A sale

1. **List.** Sam lists `amount` tokens for `price` satoshis to `script`, his
   Bitcoin address as an output script, with the `confirmations` he wants, a
   `deposit` and a `window`. The ferry takes the tokens. The offer's id is the
   hash of the ferry, Sam and a nonce he picks: see `offer_id`.
2. **Hold.** Alice holds the offer, with the deposit in native tokens. The hold
   lasts `window`, and `hold` returns her tag: the hash of the ferry, the offer
   and Alice. See `tag`.
3. **Pay.** On Bitcoin, Alice pays at least `price` to `script`, in a
   transaction that also has the output `OP_RETURN <tag>`.
4. **Relay.** Once the payment is `confirmations` deep, Alice, or anyone,
   submits the headers the relay lacks.
5. **Settle.** Anyone shows the payment, serialized without witnesses as its
   txid hashes it, and its proof. The ferry checks the tag, the amount and the
   depth, records the txid as spent, and gives Alice the tokens and her
   deposit.

The tag is why nobody else can use Alice's payment. It names the offer, so it
settles no other offer, even Sam's; and it names Alice, so whoever shows it,
the tokens are hers.

If the hold runs out, it stands until somebody else takes the offer: until
another buyer holds it or settles it, or Sam withdraws it. Then Sam keeps the
deposit. While it stands, Alice may still settle. A buyer who paid without
holding may settle while nobody else's hold lasts.

A window should leave time for the payment to confirm and sink. Six blocks take
an hour on average, two hours or more one time in fifty, and three hours or
more one time in three thousand.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Junk headers | A header must meet the target the rules give its height, and a batch must end with more work than the tip: storing a header costs what mining it does. A lighter branch is not stored. | `a_header_must_meet_its_target`, `a_header_must_carry_the_target_its_height_has`, `a_branch_with_less_work_stores_nothing` |
| A lower target | The retarget follows Core's, from the checkpoint, and the time checks bound the times a fork claims. | `the_target_changes_every_2016_blocks`, `a_header_must_be_later_than_the_median_time_past`, `a_header_may_be_two_hours_ahead_and_no_more` |
| Racing relayers | Identical batches merge; batches that disagree conflict, and one lands. | `the_same_batch_twice_in_one_block_lands_twice`, `batches_that_disagree_conflict` |
| Heavy calls | The caller pays, within bounds: 144 headers a batch, 20 levels a branch, 4,096 bytes a payment. `SUBMIT_GAS` is about twice the costliest batch. | RV32 tests |
| Storage griefing | A non-refundable item fee in native tokens for each item stored: two for each header, from its relayer; two for each offer, from its seller; one for each settlement, from its caller. `item_fee_needed` sizes it for each contract's largest item, and a test pins that size. | `relayers_pay_for_what_they_store`, `callers_pay_for_what_they_store`, `the_largest_item_fits_the_fee` |
| Holding every offer | A hold costs a deposit, which the seller keeps once the hold runs out and somebody else takes the offer. | `a_hold_that_runs_out_forfeits_its_deposit` |
| Two buyers at once | Holds and settlements write the offer's status exclusively: of two in one block, one lands. | `two_holds_on_one_offer_in_one_block_conflict`, `two_settlements_of_one_offer_in_one_block_conflict` |
| Copying a payment | The tag names the buyer, and the tokens go to them, whoever shows the payment. | `whoever_shows_a_payment_the_tokens_go_to_its_buyer`, `the_payment_must_carry_the_buyers_tag` |
| One payment for two offers | A payment settles one offer: its txid is recorded, exclusively. | `a_payment_settles_one_offer` |
| A transaction that is a Merkle node | A payment of 64 bytes could be an inner node of the tree, and is refused, as is one serialized with witnesses. | `a_64_byte_transaction_is_refused`, `a_malformed_payment_is_refused` |
| A reorganization | Depth is counted on the best chain as the settlement's block began; a replaced block has none. | `a_replaced_payment_settles_nothing` |
| A seller who backs out | The ferry holds the tokens from the listing, and a hold that lasts keeps the seller from withdrawing. | `the_seller_withdraws_an_offer_nobody_holds` |
| A slow payment | The holder may settle after the hold runs out, until somebody else takes the offer. | `a_late_buyer_settles_while_nobody_else_takes_the_offer` |

What it does not protect against:

- A light client takes the chain with the most work to be valid, and checks no
  transaction. Whoever can mine a block with a payment that never happened, and
  as many blocks on top as an offer asks, can take its tokens. Each of those
  blocks forgoes a block's subsidy, 3.125 bitcoin until 2028, and its fees, so a
  seller should ask for more confirmations on a larger sale.
- The checkpoint is trusted. Before using a relay, check its checkpoint against
  a full node.
- A relay nobody updates falls behind. The buyer, who needs the proof, has a
  reason to relay, and so does a seller who watches for payments.
- A branch replaces part of the best chain only whole, in one batch, so the
  relay cannot follow a reorganization deeper than 144 blocks.
- The relay does not check headers' versions, or testnet's special rules, such
  as its 20-minute rule and BIP94's.
- Refusing 64-byte payments closes the known forgery that passes off an inner
  node of the tree as a transaction. A rarer one hides a fake transaction below
  a real 64-byte transaction in a block. It needs a miner to include that
  non-standard transaction, and a large search for a hash. A light client that
  must rule it out also proves the coinbase, whose branch gives the tree's
  depth.
- A payment that comes after the hold runs out is at the buyer's risk: if
  somebody else takes the offer first, the bitcoin stays with the seller.
- The token is trusted, as in any market.

## Try a change

1. In `submit`, delete the check that the batch ends with more work than the
   tip. Run `cargo test -p ferry-relay --test test less_work`. The relay now
   takes a lighter branch as its best chain, so a branch with less work than
   Bitcoin's could replace the payments on it.
2. In `settle`, delete the check that the payment carries the buyer's tag. Run
   `cargo test -p ferry --test test whoever`. Once Alice's hold runs out,
   Mallory settles with Alice's payment and takes the tokens for herself.
