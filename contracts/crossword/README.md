# Crossword: a grid a crowd fills at once

A crossword that anyone may add a word to, and that thousands of people can
add to in the same block. Each word comes from a dictionary, goes on once, and
must cross a letter already on the grid. The contract keeps one rule: **every
run of two or more letters, across or down, is a word someone placed.** The
grid is always a crossword, block after block.

On a chain that runs transactions one at a time, that is easy, and slow: each
placement sees the one before it, and the shared grid takes a handful of words
a block. On Thruput, every transaction in a block reads the grid as the block
began, and words in different parts of the grid land together. That makes the
rule hard. Two words can each fit the grid as the block began, and still break
it together: two across words in neighbouring rows, each with nothing beside
it, form columns of two letters that are no words. Neither wrote a square the
other wrote, so nothing stops both. Databases call this **write skew**.

The fix is old database practice: **materialize the conflict**. A word writes
not only its letters, but the squares it needs to stay clear, so that two
words that clash write one square differently.

What makes it a Thruput example:

- **Different writes to one key conflict; identical writes merge.** Two words
  that clash write a square differently, and the runtime lets one land. Words
  that agree write their shared squares alike, and both land: two across words
  with one square between them both write that square as a block.
- **Reads never conflict, so the contract writes what it relies on.** Every
  check against the grid as the block began is backed by a write that a
  clashing word in the same block makes differently. The
  [walk-through below](#why-a-word-writes-squares-it-only-needs-clear) shows
  one clash, square by square.
- **A dictionary of any size, for one hash of storage.** The contract stores
  the root of a Merkle tree of the word list. Each placement brings its word's
  proof: up to 24 hashes, enough for 16 million words.

Read [Counter](../counter/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/grid.rs`](src/grid.rs) | The rules, and what a word writes. Pure: a client runs `Grid::plan` off chain against the squares it has seen. |
| [`src/dictionary.rs`](src/dictionary.rs) | A word's leaf, and checking a proof against the root. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: starting it with a seed word, placing, quoting, scores, and fees. |
| [`tests/test.rs`](tests/test.rs) | Native tests: the rules, clashes in one block, a crowd, and fees. |
| [`tests/common/mod.rs`](tests/common/mod.rs) | Building the dictionary's tree off chain, as a client does, and checking that a grid is a crossword. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | Gas for the costliest placement, in the RV32 guest. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p crossword --locked
```

Expected: **24 tests pass**, and 1 RV32 test is ignored natively. The expected
exceptions can appear in the test output; the final result is what determines
success. `a_crowd_keeps_the_grid_a_crossword` prints the grid a crowd built: run
it with `-- --nocapture crowd` to see it.

To run the RV32 test, which builds the contract for the guest and measures gas:

```sh
thruput test -p crossword
```

## The grid

A grid is up to 1,024 squares on a side. Square `(0, 0)` is at the top left;
an across word reads east, a down word south. A square holds nothing, a
letter, or a **block**, on which no letter may ever go. Each square also holds
the two edges to its east and south neighbours, and an edge is **open**,
**joined**, or **cut**.

A word of 2 to 16 lowercase letters keeps the grid a crossword by what it
writes around itself:

- **A block at each end.** Nothing can extend it.
- **A join between its letters.** A joined edge is never joined again, so no
  word runs along another.
- **A cut beside each letter it adds.** A new letter stands alone in the other
  direction until a word crosses it. A letter may go on the far side of a cut
  edge only with a word that crosses the letter, and joins the edge.

Here "hut" and "pun" go down from the "h" and the "p" of the seed, "thruput",
and "at" and "on" cross their "t" and "n":

```text
...#..#.....
.#thruput#..
...u..u.....
.#at#on#....
...#..#.....
```

A word scores a point for each of its letters, crossings included. Scores are
`Balance`s, so one player's placements in one block add up without
conflict.

## Why a word writes squares it only needs clear

Take "hut" and "run", down from the "h" and the "r" of "thruput", sent in one
block:

```text
...##.......
.#thruput#..
...uu.......
...tn.......
...##.......
```

Each fits the grid as the block began. Together they make "uu" and "tn"
across, which are no words. A square's record holds the edge to its east
neighbour, so the edge between the two "u"s is stored in the square of the "u"
of "hut", `(3, 6)`, and both words write that square:

| Square `(3, 6)` | Written by "hut" | Written by "run" |
| --- | --- | --- |
| Content | `u` | empty |
| East edge | cut | cut |
| South edge | joined | open |

"hut" writes it with its letter. "run", which needs it clear, writes it empty,
with the edge to its own "u" cut. The two writes differ, so they conflict, and the
runtime lets whichever commits first land. The other fails at commit, with
nothing written and nothing paid, and from the next block it is refused with
`Touches`. `words_side_by_side_clash_and_one_lands` runs this in both orders.

If the two words agree, their writes are the same, and both land. "at" and
"on" in the picture above both write the square between them as a block, so
they go on in one block (`words_that_share_a_block_both_land`).

Clashes are found square by square, not word by word, so the rule is
conservative: two words that write a square differently clash even where they
would fit together. Two new words that would cross at a square neither found a
letter in are one case: one lands, and the other fits from the next block, as
a crossing (`a_new_crossing_waits_a_block`).

`a_crowd_keeps_the_grid_a_crossword` checks all of this against a crowd. For 20
blocks it offers 40 words a block, each fitting the grid as its block began,
and commits them in a random order. Most clash, since they crowd round the same
letters: 92 of 799 land. After every block, every run of letters across and
down is a placed word. Here is the grid at the end:

```text
................h.#.....
............#idea#cash#.
.........#new#.#t.r.....
............a##deny#....
..........#ash#i#.#.....
........#.a.#east#......
......##girl#r.h........
..#.#.g.o.m#led#..#.....
..l.y#run###a#.b.#hop#..
#came#e.e#egg#tar#o.....
.#n#shy##c.a#t.n..l.#.#.
#bet#i#crossword##you#b.
.i#o#sir#s.#.e.##.##s#u.
#gin##.o#tea##mat##feed#
.#n#chip##.p.#.#o#.i#n##
.#n#.o.#.#keen#cog#red#h
.e#dip#t...##ego#aim##.u
#r#u#even##put#o#i##gave
gate##.n.a.u.##kind##g.#
i#o#...##rub#..#n#edge#.
v#yak##him##..##cow#o#f.
e.#r...a#yam#.s.h.##door
#nut##kid#.u..a.#...#.o.
...#...r..#glad#..#card#
```

## The dictionary

The deployer picks a word list and starts the crossword with the root of its
Merkle tree. A word's leaf is the SHA-256 of a domain tag and its letters; a
node is the SHA-256 of its two children, the smaller first, so a proof is just
the siblings on the way up. The deployer publishes the list, anyone can check
it against the root, and a client builds proofs from it, as
[`tests/common/mod.rs`](tests/common/mod.rs) does with the `sha2` crate.

The list is the whole policy. Leave out two-letter words, and nobody can place
one; leave out a slur, and it never goes on the grid.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Two words that break the grid together | Each writes the squares it needs clear, so a clash is a write conflict | `words_side_by_side_clash_and_one_lands`, `a_crowd_keeps_the_grid_a_crossword` |
| Words that agree, turned away needlessly | Identical writes merge | `words_that_share_a_block_both_land`, `words_apart_land_in_one_block` |
| One placement sent twice, scoring twice | The word's entry is written with `set_exclusive`: each word goes on once | `a_word_placed_twice_in_one_block_lands_once` |
| Storage griefing | Each placement pays the item fee for every item it stores, in its own transaction, so the contract holds no float for a block | `placements_pay_for_what_they_store`, `a_block_of_placements_brings_its_own_fees`, `the_largest_item_fits_the_fee` |
| An endless grid | Each word goes on once, so the dictionary bounds the grid's words, and every square is paid for | `a_word_goes_on_once` |
| Heavy calls | At most 16 letters and 24 proof hashes. Nothing loops over other words | `tests/test_rv32.rs` |

Gas, from `thruput test -p crossword` (SDK 0.67.0, CLI 0.49.1), with storage
priced and a 24-hash proof:

| Call | Gas |
| --- | ---: |
| Place 16 letters, adding 15, each beside a new square | 1.52M |
| Quote the same word | 1.40M |
| Place 3 letters | 0.49M |
| Read a square | 0.08M |

Most of a placement is reading the squares it writes. `PLACE_GAS` is 3M, about
twice the costliest. The contract's RV32 code is 35.7 KB, of the chain's 64 KiB.

What the design does not protect against:

- **Front-running.** Placements are first come, first served. Someone who sees
  a placement before it lands can place a clashing word in the same block, or
  take the word first.
- **Squatting.** A player may place many words early, and long words where
  they block others. Each costs its fees.
- **Scores are only points.** A deployer who pays prizes for them should expect
  players to race for long words, and bots.
- **The dictionary is the deployer's.** The root is fixed when the crossword
  starts. The contract cannot tell a real word from any other string in the
  list.
- **Fees can be paid twice.** Two words in one block that both write a new
  square both pay its item fee. The contract keeps the second.

## Try a change

1. In `Grid::plan`, stop writing the square beside a new letter: change
   `if !blocked {` to `if false {`. Run
   `cargo test -p crossword side_by_side`: "hut" and "run" both land, and the
   grid has "uu" across.
2. In `Crossword::write`, write the word's entry with `set` instead of
   `set_exclusive`. Run `cargo test -p crossword twice`: alice's placement,
   sent twice in one block, lands twice, and scores 6.
3. In `Grid::plan`, stop blocking a word's ends: change the `EMPTY` arm that
   pushes a block to `EMPTY => {}`. Run `cargo test -p crossword extends`:
   "at" goes down column 1, and its "t" lands just before "thruput", making
   "tthruput" across.
