# Sandpile: a pile a crowd builds and topples at once, and that ends the same in any order

A sandpile is a grid of cells that hold grains. Anyone may pour grains onto a
cell. A cell with four grains or more is unstable, and anyone may topple it: it
gives one grain to each of its four neighbours, and a grain given past the edge
falls off. Toppling a cell can make its neighbours unstable, so one grain can
set off an avalanche that runs until every cell holds three grains or fewer.
This is the Bak–Tang–Wiesenfeld sandpile (1987), the first model of
self-organized criticality.

The pile has a property few shared worlds have: it is *abelian* (Dhar, 1990).
Whatever order the grains arrive in, and whatever order the cells topple in, it
ends in the same pile, after the same number of topplings of each cell. Pour
1,200 grains onto the middle of a 31 × 31 pile, and after 26,743 topplings, in
any order, it is this:

```text
                      ░░░░▒▒▒▒▒▒▒▒▒▒░░░░
                  ░░▓▓  ▓▓  ▒▒▒▒▒▒  ▓▓  ▓▓░░
                ▒▒░░░░▒▒▒▒▓▓▒▒▓▓▒▒▓▓▒▒▒▒░░░░▒▒
            ░░▓▓▓▓▒▒▓▓▓▓▓▓▓▓  ▓▓  ▓▓▓▓▓▓▓▓▒▒▓▓▓▓░░
          ░░  ▒▒▓▓▓▓  ▒▒▓▓▒▒▓▓░░▓▓▒▒▓▓▒▒  ▓▓▓▓▒▒  ░░
          ▓▓▒▒▒▒░░▓▓▓▓▓▓▒▒▓▓▓▓▓▓▓▓▓▓▒▒▓▓▓▓▓▓░░▒▒▒▒▓▓
        ▒▒▓▓▓▓░░  ▒▒░░▒▒▒▒▓▓  ▓▓  ▓▓▒▒▒▒░░▒▒  ░░▓▓▓▓▒▒
      ░░░░▒▒▓▓▓▓▒▒  ▓▓▓▓▓▓▓▓░░▓▓░░▓▓▓▓▓▓▓▓  ▒▒▓▓▓▓▒▒░░░░
      ▓▓░░▓▓  ▓▓░░▓▓▒▒▒▒▓▓▓▓▒▒  ▒▒▓▓▓▓▒▒▒▒▓▓░░▓▓  ▓▓░░▓▓
    ░░  ▒▒▓▓▒▒▓▓▒▒▓▓▒▒▒▒▒▒▒▒▒▒▓▓▒▒▒▒▒▒▒▒▒▒▓▓▒▒▓▓▒▒▓▓▒▒  ░░
    ░░▓▓▒▒▓▓▓▓▒▒▒▒▓▓▓▓▒▒  ▓▓▒▒░░▒▒▓▓  ▒▒▓▓▓▓▒▒▒▒▓▓▓▓▒▒▓▓░░
    ▒▒  ▓▓▓▓▒▒▓▓▓▓▓▓▓▓▒▒▓▓▒▒▓▓░░▓▓▒▒▓▓▒▒▓▓▓▓▓▓▓▓▒▒▓▓▓▓  ▒▒
    ▒▒▒▒▒▒  ▓▓▓▓  ░░▒▒▒▒▒▒▓▓▒▒░░▒▒▓▓▒▒▒▒▒▒░░  ▓▓▓▓  ▒▒▒▒▒▒
    ▒▒▒▒▓▓▓▓░░▓▓▓▓▓▓  ▓▓░░░░░░  ░░░░░░▓▓  ▓▓▓▓▓▓░░▓▓▓▓▒▒▒▒
    ▒▒▒▒▒▒  ▓▓▓▓  ░░▒▒▒▒▒▒▓▓▒▒░░▒▒▓▓▒▒▒▒▒▒░░  ▓▓▓▓  ▒▒▒▒▒▒
    ▒▒  ▓▓▓▓▒▒▓▓▓▓▓▓▓▓▒▒▓▓▒▒▓▓░░▓▓▒▒▓▓▒▒▓▓▓▓▓▓▓▓▒▒▓▓▓▓  ▒▒
    ░░▓▓▒▒▓▓▓▓▒▒▒▒▓▓▓▓▒▒  ▓▓▒▒░░▒▒▓▓  ▒▒▓▓▓▓▒▒▒▒▓▓▓▓▒▒▓▓░░
    ░░  ▒▒▓▓▒▒▓▓▒▒▓▓▒▒▒▒▒▒▒▒▒▒▓▓▒▒▒▒▒▒▒▒▒▒▓▓▒▒▓▓▒▒▓▓▒▒  ░░
      ▓▓░░▓▓  ▓▓░░▓▓▒▒▒▒▓▓▓▓▒▒  ▒▒▓▓▓▓▒▒▒▒▓▓░░▓▓  ▓▓░░▓▓
      ░░░░▒▒▓▓▓▓▒▒  ▓▓▓▓▓▓▓▓░░▓▓░░▓▓▓▓▓▓▓▓  ▒▒▓▓▓▓▒▒░░░░
        ▒▒▓▓▓▓░░  ▒▒░░▒▒▒▒▓▓  ▓▓  ▓▓▒▒▒▒░░▒▒  ░░▓▓▓▓▒▒
          ▓▓▒▒▒▒░░▓▓▓▓▓▓▒▒▓▓▓▓▓▓▓▓▓▓▒▒▓▓▓▓▓▓░░▒▒▒▒▓▓
          ░░  ▒▒▓▓▓▓  ▒▒▓▓▒▒▓▓░░▓▓▒▒▓▓▒▒  ▓▓▓▓▒▒  ░░
            ░░▓▓▓▓▒▒▓▓▓▓▓▓▓▓  ▓▓  ▓▓▓▓▓▓▓▓▒▒▓▓▓▓░░
                ▒▒░░░░▒▒▒▒▓▓▒▒▓▓▒▒▓▓▒▒▒▒░░░░▒▒
                  ░░▓▓  ▓▓  ▒▒▒▒▒▒  ▓▓  ▓▓░░
                      ░░░░▒▒▒▒▒▒▒▒▒▒░░░░
```

(A blank is 0 grains, `░` 1, `▒` 2 and `▓` 3.) The tests pour this pile and
topple it on chain: `the_middle_of_the_pile_makes_the_picture`.

What makes it a Thruput example:

- **The runtime's rule for mergeable integers is the pile's physics.** A
  cell's grains are `NNInt`s. A pour adds to its cell; a toppling takes the
  cell's grains, four for each time it topples, and adds one to each
  neighbour. Thruput admits a block's takings from an integer only up to what it
  held when the block began, and counts what is added to it from the next
  block. So in each block, a cell topples at most as many times as the grains it
  started the block with allow, however many transactions try. The contract
  never checks that a cell has the grains it gives away. The runtime does.
- **Grains rest for the rest of the block they land in.** Each cell keeps its
  grains in two slots. Everything a block adds to a cell, poured or given by a
  toppling neighbour, goes into the cell's fresh slot for that block, and a
  toppling spends only the other slot, which nothing adds to in that block. The
  runtime already counts additions from the next block; the slots make the
  contract see the cell the way the runtime does, even within a transaction
  that has added to it. See [Why grains rest a block](#why-grains-rest-a-block).
- **A crowd acts in one block.** Pours onto one cell merge. Topplings of
  different cells merge, even where they give grains to the same neighbour. A
  pour and a toppling of one cell share a block. Only two topplings of one cell
  in one block conflict, and the runtime admits the first.
- **Order cannot matter, and the tests check that it does not.** A crowd of
  pourers and topplers acts at random for thirty blocks, its transactions commit
  in random orders, and the topplers trip over each other. The pile ends exactly
  as a one-cell-at-a-time reference stabilizes the same pours, after exactly the
  same number of topplings.
- **Nobody has to be on duty.** Pours pay a pot, and toppling a cell pays the
  toppler a share of it. Toppling needs no permission and cannot be done wrong:
  the worst a toppler can do is lose a race for a cell.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/grid.rs`](src/grid.rs) | The grid: neighbours, sets of cells, and the reference that stabilizes a pile one cell at a time. Pure, and usable off chain. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: the slots, pouring, toppling, the pot, and views. |
| [`tests/test.rs`](tests/test.rs) | The native tests. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | Gas and stack in the RV32 guest, and the guest against the reference. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p sandpile --locked
```

Expected: **24 tests pass**, and 2 RV32 tests are ignored.

The native tests start a pile empty, and refuse bad terms. Pours add grains and
pay the pot, and thirty pourers pour onto one cell in one block. Poured grains
rest for the rest of their block, even from the transaction that poured them,
and topple from the next. A cell topples as many times at once as its grains
allow, and gives its grains past the edge away. A cell whose grains are split
between its slots gathers them when named, and topples in the next block. One
transaction cannot topple a cell twice in a block, by pouring onto it or by
toppling its neighbours first. Two topplings of one cell in one block conflict,
and only the first toppler is paid; topplings of different cells, and a pour and
a toppling of one cell, share a block, though the pour's grains make no room for
a second toppling. Two neighbours with six grains each end with three each, as
the rules say, however two topplers try to topple them. Crowds on piles of 6 × 6
and 11 × 11 end in the reference pile, and the middle of a 31 × 31 pile makes
the picture above. Topplers are paid a share of the pot for each cell, and a
block that topples every cell pays out no more than the pot held. With storage
priced, the founder pays for every item the pile will store, and pours and
topplings store nothing.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p sandpile
thruput test -p sandpile
```

They run, in the RV32 guest, on the largest pile, 32 × 32:

| Run | Gas |
| --- | ---: |
| Start the pile: 2,048 slots | 1.49M |
| Pour | 0.13M |
| Topple 1 cell | 0.17M |
| Topple 32 cells | 1.51M |
| Topple 512 cells | 22.8M |
| Topple 1,024 cells, the whole pile | 45.5M |
| `unstable`, reading 2,048 slots | 78.0M |

A toppling call costs 0.12 million, and each cell it topples about 44 thousand
more. Nearly all of that is reading the cell's rested slot, at about 38
thousand a read: the six integers a toppling writes cost little. So `unstable`,
a view that reads both slots of every cell, costs more than toppling the whole
pile. A client whose node caps views lower can read `row`s, at 2.4 million each,
and pick out the unstable cells itself. `topple_gas(cells)` and `POUR_GAS` are
about twice what was measured. No call's stack goes past 12 KiB of the guest's
default 30, and the contract's code is 25 KB. A second guest test pours onto a
9 × 9 pile and topples it until it is stable, and requires it to end in the
reference pile.

## Why grains rest a block

The runtime checks a block's takings from an integer against what it held when
the block began, and lets additions count from the next block. But a
transaction reads its own additions: an `NNInt`'s `get` is the value at the
block's start plus what this transaction has added. If a toppling could spend
grains added in its own block, a transaction could make a cell's takings look
smaller than they are.

Pour four grains onto a cell and topple it, in one transaction, again and
again: each pour refills what the toppling took, so the cell's integer never
falls, the runtime sees no takings at all, and the toppler is paid for every
round. Or take two neighbours with six grains each. Toppled one at a time, the
first gives the second a grain, the second topples and gives one back, and each
ends with three: neither can topple again. Now let each of two transactions
topple both, four grains at a time: each takes four from each cell and gives one
back, so each cell is down three in each transaction, six between them, which is
just what each began the block with. The runtime would admit both, and both
cells would end empty, which no order of topplings can do.

So each cell keeps its grains in two slots, and the block height's parity picks
one as the block's fresh slot. Every grain a block adds to a cell goes into the
fresh slot, and a toppling spends only the other, the rested slot: it takes all
of it, gives four grains' worth to the neighbours' fresh slots for each time the
cell topples, and moves the rest into the cell's own fresh slot. Nothing adds to
a rested slot in its block, so what a toppling reads there is what the cell held
when the block began, less anything this transaction already took. A second
toppling of the cell in the same transaction finds nothing left to take, and of
two transactions that each take it all, the runtime admits one.

The cost is a block's delay. A grain can topple from the block after it lands,
which is when the runtime would count it anyway. A cell with fewer than four
grains in either slot, though four or more in all, gathers them into one slot
when it is named, and topples in the next block.

`a_transaction_cannot_topple_its_own_pours` pours and topples in one
transaction, and `a_cell_topples_once_a_block_however_a_transaction_feeds_it`
topples a cell's four neighbours between two topplings of it. Each toppling
happens once.

## The same pile in any order

A legal toppling takes four grains from a cell that has them. Dhar showed that
from any pile, every sequence of legal topplings that ends in a stable pile
ends in the same one, with each cell toppled the same number of times. Pours
only add grains, so a toppling that was legal stays legal after a pour, and
pours can always be moved ahead of topplings. So once everyone stops pouring
and the pile settles, it is the pile the pours make, stabilized in any order.

Each block on chain is a legal step: every toppling spends grains its cell began
the block with (see above), and the runtime admits no more topplings of it than
those grains allow. Which transactions
land, in what order, and who topples which cells, changes how fast the pile
settles, not where.

The number of topplings is fixed too. `totals().topplings` after the crowd
tests equals the reference's count exactly.

## Topplers and the pot

Every grain costs `price` in the currency, and all of it goes to the pot.
Toppling a cell pays the toppler `share_ppm` millionths of the pot as the block
began. A toppler names cells, and is paid for each that topples.

`initialize` requires `share_ppm × cells ≤ 1,000,000`. A cell topples once a
block, so a block pays out at most the whole pot, even if every cell topples in
it, split among any number of topplers. (A transaction that pours before it
topples is paid a share of what it poured too, which is less than it put in.)
The pot's payments are takings from an `NNInt` too, and the runtime checks them
the same way.

The share sets how fast the pot pays out. At the largest share, a block that
topples every cell takes the whole pot; a share an eighth of that takes at most
an eighth of the pot a block, and leaves the rest to pay for the rest of the
avalanche.

Toppling is a race. Anyone can watch for unstable cells (`unstable` returns
them as a set) and name them. Topplers that name the same cell in one block
conflict, and only the first lands; topplers that split the pile between them,
say by rows, all land.

Pouring a grain onto a cell with three makes a toppling in the next block, and
avalanches can make many. So a toppler could pour to make work for itself. That
is fine: it pays the price of each grain into the pot, and only real topplings,
of grains that have rested, are paid, each cell once a block. A pot that pays a
toppling more than a grain costs draws such pourers, whose grains and topplings
draw it back down.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Toppling a cell on grains it does not have | A toppling takes from a cell's rested slot without checking. The runtime admits a block's takings only up to what the slot held when the block began. | `two_topplings_of_one_cell_in_one_block_conflict`, `a_pour_makes_no_room_for_another_toppling_in_its_block` |
| Toppling on grains added in the same block | Pours and gifts go to the fresh slot, and topplings spend only the rested one. | `poured_grains_rest_a_block_before_they_topple`, `a_transaction_cannot_topple_its_own_pours`, `a_cell_topples_once_a_block_however_a_transaction_feeds_it`, `neighbours_cannot_topple_on_each_others_grains` |
| Being paid twice for a cell | A toppling takes the whole rested slot. A second in the same transaction finds it empty; one in another transaction is left out, with its payment. | `two_topplings_of_one_cell_in_one_block_conflict`, `a_transaction_cannot_topple_its_own_pours` |
| A pile that depends on who wins races | The abelian property: every order of legal topplings ends in the same pile. | `a_crowd_ends_in_the_same_pile_whatever_the_order`, `a_crowd_on_a_wider_pile_ends_in_the_same_pile_too`, `the_middle_of_the_pile_makes_the_picture` |
| Draining the pot | Payments are a share of the pot as the block began, and a block's shares add to at most one. The pot is an `NNInt`, so the runtime would refuse more anyway. | `a_block_pays_out_no_more_than_the_pot` |
| Pours and topplings blocking each other | Pours only add. Topplings only take from the cells they topple, and add to others. | `a_crowd_pours_onto_one_cell_in_one_block`, `topplings_of_different_cells_land_together`, `a_pour_and_a_toppling_of_one_cell_share_a_block` |
| Storage griefing | `initialize` creates every item the pile will store, and the founder pays for them. Pours and topplings only rewrite them. | `pours_and_topplings_store_nothing`, `the_founder_pays_for_the_pile_at_its_start` |
| Heavy calls | A pile is at most 32 × 32. A toppling call does fixed work for each cell it names, and the caller names them. `unstable` reads both slots of every cell. | RV32 tests |
| Integers that overflow | A pour adds at most 2³² grains, and `price` is checked so that its payment fits. A cell would need 2⁹⁵ pours to overflow. | `a_pour_is_onto_the_pile_and_of_some_grains`, `terms_are_checked` |
| An admin | There is none. The founder starts the pile, and has no power over it after. | |

What it does not protect against:

- **A pile that never settles.** Pours keep coming as long as anyone pays for
  them, and a cell that topples now may be unstable again next block. The pile
  is only ever stable between pours.
- **Slow avalanches.** A cell topples at most once a block, a grain rests a
  block before it can topple, and an avalanche crosses the pile a cell at a
  time. A large pour onto a large pile takes hundreds of blocks to settle.
- **Topplers that skip blocks.** Grains a block adds to a cell can topple only
  in a block of the other parity. If topplers act only in even blocks, the
  grains given in even blocks wait for someone to act in an odd one. A keeper
  that topples every block keeps both slots moving.
- **The block producer.** It picks which of two conflicting topplers lands, and
  so who is paid.
- **The currency is trusted.** A token that refuses transfers stops pours and
  paid topplings.
- **Dust.** Payments round down, so the pot keeps a few units no toppling can
  take.

## Try a change

1. In `topple`, give the neighbours their grains in their rested slots instead
   of their fresh ones: `slot(next, rested)` for `slot(next, fresh)`. Run
   `cargo test -p sandpile once_a_block`. The transaction topples the cell, its
   four neighbours, and the cell again, on the four grains they just gave it,
   and is paid for the cell twice.
2. In `topple`, empty the rested slot with `set(0)` instead of taking its grains
   with `inc(-held)`. Run `cargo test -p sandpile two_topplings`. Both topplers
   set the same value, and identical sets merge, so both land and both are paid,
   and the neighbours get grains the cell gave only once: the pile has grains
   nobody poured.
