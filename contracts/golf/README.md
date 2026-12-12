# Golf: the shortest program wins, and the chain runs every entry

Code golf on chain. A sponsor opens a *hole*: a target of up to 64 bytes, such as
`Hello, World!`, and a prize. Golfers write [Brainfuck](src/bf.rs) programs that
print it, and the shortest wins. Nobody judges the entries, and nobody has to be
trusted to run them: the contract runs every one, for up to 16.8 million steps,
and an entry counts only if it prints the target exactly.

A hole plays in two phases, so that nobody can copy an entry:

- **Play.** A golfer commits to an entry by its hash, which names the golfer. A
  golfer may commit again as often as they like, each time with a later date.
- **Reveals.** Once play closes, each golfer reveals the program they committed
  to, and the contract runs it. By then nobody can commit, so an entry seen in a
  reveal is too late to copy.

When reveals close, the shortest entry wins. Of two entries of one length, the
one committed earlier wins. Golfers who committed entries of one length in the
same second share the prize.

What makes it a Thruput example is what the hole asks of the chain:

- **A run of millions of steps in one transaction.** A step costs about 31 gas in
  the RV32 guest, so the longest run a hole may allow takes about 530 million
  gas, within a transaction's budget. The golfer who reveals pays for their own
  run, so a slow entry costs nobody else anything.
- **A leaderboard a crowd posts to at once.** Revealing writes only the golfer's
  own card and some counts that merge. A hundred golfers reveal in one block
  without conflict, even when each improves on the last. Nothing holds "the best
  score" as a value, so a rival cannot get your better entry left out of a
  block by revealing a worse one beside it. The winner is found afterwards, by
  walking down the counts in at most 320 reads.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p golf --locked
```

Expected: **31 tests pass**, in three files.
[`tests/bf.rs`](tests/bf.rs) runs the interpreter on its own. Two well-known
"Hello, World!" programs print. Cells wrap, the tape has ends, and only
instructions are allowed. Brackets must match, the output must be exactly the
target, and every instruction is a step. Over 20,000 random programs, it agrees
with a second interpreter that has no bracket table.
[`tests/leaderboard.rs`](tests/leaderboard.rs) posts scores from forty
transactions in one block, and finds the lowest.
[`tests/test.rs`](tests/test.rs) runs the contract. The shortest entry wins, an
earlier commitment breaks a tie, and golfers tied in both share the prize. A
crowd of 100 commits in one block and reveals in one block, in either order,
with the same outcome. A rival in the last block cannot knock out a better
entry. A reveal must be what was committed. An entry that misses is refused,
with the reason. Each step has its window, and a golfer pays the green fee once,
reveals once and is paid once. The hole settles once, and a hole nobody solves
returns the prize. Under the network's storage prices, green fees pay for what
golfers store. Expected exceptions can appear in the output; the final result is
what determines success.

With the CLI installed, build the two RV32 artifacts the guest tests load, and
run them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p golf
thruput test -p golf
```

They run, in the RV32 guest:

| Run | Steps | Gas |
| --- | ---: | ---: |
| Reveal "Hello, World!" in 72 bytes | 16,571 | 593k |
| Reveal the same, padded to 512 bytes, the longest entry | 17,011 | 613k |
| Reveal an entry that takes nearly `MAX_STEPS` | 16,728,123 | 526M |
| Settle, at the deepest walk of the leaderboard | | 12.3M |
| Claim, at the deepest walk of the leaderboard | | 12.3M |

## How a hole plays

From [the first test](tests/test.rs), a hole whose target is `Hello, World!`:

| Golfer | Commits at tick | Entry | Length |
| ------ | --------------: | ----- | -----: |
| Alice  | 1 | Set each byte from the last with `+` or `-`, and print it | 366 |
| Bob    | 2 | The same, with a loop for the first letter | 318 |
| Carol  | 3 | `+[-->-[>>+>-----<<]<--<---]>-.>>>+.>>..+++[.>]<<<<.+++.------.<<-.>>>>+.` | 72 |

Carol committed last, and wins: length comes first. A tick is a second since the
hole opened. Had Bob committed the 72-byte entry instead, he would win, since
he committed a tick before Carol; had they committed it in the same second, they
would share the prize.

The interpreter's rules are in [`bf.rs`](src/bf.rs). The program is the seven
instructions `+ - < > [ ] .` and nothing else, not even comments. Cells are 8
bits and wrap. The tape has 4,096 cells, and the pointer starts in the middle,
so a program may move either way first; moving off an end is a miss. Every
instruction executed is a step. A run must print the target exactly and end
within the hole's budget of steps. It stops as soon as it prints a wrong byte.

## Why it holds up

- **Nobody can copy an entry.** A commitment is the hash of the hole, the
  golfer, a salt and the program, so it is no use to anyone else, and Eve
  committing to Alice's hash gets her nothing. Reveals start only when play has
  closed, so once a program is public, nobody can commit to it.
- **A copy cannot win a tie.** Of two entries of one length, the earlier
  commitment wins. Sharing is only for golfers who committed in the same
  second, which a copier, seeing an entry only once it is revealed, never has.
- **The golfer pays for the run.** The contract runs an entry inside the reveal,
  on the reveal's own gas. The hole's `max_steps` bounds the longest run, and
  [`reveal_gas`](src/implementation.rs) gives the gas limit for an entry of a
  given number of steps. A golfer learns those steps before revealing, by
  running the entry with [`golf::bf::run`](src/bf.rs). A run that goes wrong
  stops at the first wrong byte.
- **Reveals do not conflict.** A reveal writes the golfer's own card, and adds
  one to a count at each of five levels of the leaderboard. Additions merge, so
  any number of reveals land in one block.
- **The race a best-score value would lose cannot happen.** If the leader were
  one value, two reveals that both improved on it in one block would write it
  differently, and the block would leave one out. In the last block of reveals,
  a rival with a worse entry could reveal beside a better one, and the block
  might drop the better one. The rival test reveals both in the last block, and
  both land.
- **The winner is found in a bounded walk.** A score packs an entry's length
  above its tick, so lower is better. The [leaderboard](src/leaderboard.rs)
  counts scores in a tree, six bits a level: each node counts the scores that
  start with its digits. The lowest score is the first nonzero child at each of
  five levels, at most 64 reads a level, whatever was revealed.
- **Once is once.** A golfer's first commitment, a reveal, and the hole's opening
  are each written with an exclusive lock, so a second in the same block
  conflicts. A claim and the settlement each delete something exclusively, the
  golfer's commitment or the hole's marker that it is open. Two plain deletes of
  one key would not conflict.
- **Settling needs no deposit.** Settling deletes the open marker and writes
  nothing else in the hole's storage, so it can pay the sponsor every native
  token the hole holds. Writing
  an outcome would need a storage deposit at commit, and the hole would have
  given it away.
- **Golfers pay for what they store.** A golfer leaves a commitment, a card and
  up to five new counts. The green fee pays for them, and is not refunded,
  because the card stays as the hole's public record.
  [`green_fee_needed`](src/implementation.rs) sizes it from the network's price
  of a commitment. What the fees do not spend goes to the sponsor.
- **Nothing can stay stuck.** Once reveals close, the leaderboard no longer
  changes, and it is the outcome. A winner can claim whether or not the hole
  has settled. A hole nobody solves gives the prize back to the sponsor.
- **The sponsor has no power over a running hole.** They set the terms and fund
  the prize. They cannot change, pause or end the hole.

What it does not protect against:

- **Tokens are trusted.** The prize is whatever token the sponsor names. A prize
  of the native token is refused, because the hole's own native tokens pay for
  its storage.
- **Block producers choose what to include.** One can leave a reveal out of the
  last block of reveals. Reveal early: nothing is gained by waiting, since the
  order is set by commitment, not by reveal.
- **Colluders can share.** Golfers who agree to commit one entry in the same
  second split the prize between them. Nobody else can join them, since a
  commitment cannot be copied.
- **A search can win.** For a short target, a computer can try every short
  program. A sponsor who wants a contest of skill picks a target with no short
  answer within reach of a search.

## Use it

The sponsor deploys the contract and calls `initialize(terms)` in one
transaction, with an allowance on the prize token for the prize. On a network
that prices storage, they first send the contract's address native tokens for
its own two items, its terms and the open marker, and set `green_fee` to at
least `green_fee_needed(item)`, where `item` is the network's price of a
36-byte data item (`baseDataItemCost` plus 36 times `bytestringCostPerByte` in
the RPC's storage costs).

A golfer grants the contract an allowance on the native token for the green
fee. During play, they pick a random 32-byte salt, and call `commit(hash)` with
the hash [`commitment`](src/implementation.rs) describes: SHA-256 of
`thruput-examples/golf/commitment`, the hole's address, their own address, the
salt, and the program, in that order. They keep the program and the salt. Once
play closes, they call `reveal(program, salt)` with a gas limit of
`reveal_gas(steps)`. `leader_now()` shows the best entry revealed so far.

Once reveals close, anyone calls `settle()`, and anyone calls `claim(golfer)`
for each winner. Each needs at most `WALK_GAS`.

## Read

1. [`bf.rs`](src/bf.rs): the interpreter. The brackets are paired once before
   the run, and the target is checked as the program prints it.
2. [`leaderboard.rs`](src/leaderboard.rs): counts that merge, and the walk that
   finds the lowest score.
3. [Implementation](src/implementation.rs): `commit` for the first commitment's
   exclusive write and fee; `reveal` for the hash, the run and the post;
   `settle` and `claim` for the walk and the exclusive deletes.
4. [Interpreter tests](tests/bf.rs) and [leaderboard tests](tests/leaderboard.rs).
5. [Native tests](tests/test.rs): `env.transaction().build()` executes several
   transactions before any commits, which is how a test puts them in one block.
   `conflicts` shows why a transaction was left out.
6. [RV32 tests](tests/test_rv32.rs): the longest runs and the deepest walk, in
   the guest.

## Try a change

In `reveal`, replace `entry.set_exclusive(&card)` with `entry.set(&card)` and
rerun. `a_golfer_reveals_once` fails: both reveals commit, because identical
writes merge, and the golfer's score is counted twice, so they would share the
prize with themselves.

In `claim`, replace `entry.delete_exclusive()` with `entry.delete()` and rerun.
`a_claim_pays_once` fails: both claims commit, and Alice is paid twice, the
second time out of Bob's share.
