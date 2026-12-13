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

- **The runtime's rule for mergeable integers is the pile's physics.** Each
  cell's grains are an `NNInt`. A pour adds to its cell; a toppling takes four
  grains from its cell, for each time it topples, and adds one to each
  neighbour. Thruput admits a block's takings from an integer only up to what it
  held when the block began, and counts what is added to it from the next
  block. So in each block, a cell topples at most as many times as the grains it
  started the block with allow, however many transactions try. The contract
  never checks that a cell has the grains it gives away. The runtime does.
- **A crowd acts in one block.** Pours onto one cell merge. Topplings of
  different cells merge, even where they give grains to the same neighbour. A
  pour and a toppling of one cell share a block. Only two topplings of one cell
  in one block conflict, and the runtime admits the first.
- **One colour of a checkerboard topples in each block.** Even blocks topple
  the cells of one colour, and odd blocks the other. A cell's neighbours are the
  other colour, so a cell never gains grains in a block from a toppling it could
  then spend in that block. Without this, two transactions could each topple
  two neighbours on each other's grains, and the runtime would admit both. See
  [Why one colour a block](#why-one-colour-a-block).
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
| [`src/grid.rs`](src/grid.rs) | The grid: neighbours, colours, sets of cells, and the reference that stabilizes a pile one cell at a time. Pure, and usable off chain. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: pouring, toppling, the pot, and views. |
| [`tests/test.rs`](tests/test.rs) | The native tests. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | Gas and stack in the RV32 guest, and the guest against the reference. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p sandpile --locked
```

Expected: **22 tests pass**, and 2 RV32 tests are ignored.

The native tests start a pile empty, and refuse bad terms. Pours add grains and
pay the pot, and thirty pourers pour onto one cell in one block. A cell topples
only in blocks of its colour, as many times at once as its grains allow, and
gives its grains past the edge away. Two topplings of one cell in one block
conflict, and only the first toppler is paid; topplings of different cells, and
a pour and a toppling of one cell, share a block, though the pour's grains make
no room for a second toppling until the next block. Two neighbours with six grains
each end with three each, as the rules say, however two topplers try to topple
them. Crowds on piles of 6 × 6 and 11 × 11 end in the reference pile, and the
middle of a 31 × 31 pile makes the picture above. Topplers are paid a share of
the pot for each cell, and a block that topples every cell of a colour pays out
no more than the pot held. With storage priced, the founder pays for every item
the pile will store, and pours and topplings store nothing.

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
| Start the pile: 1,024 cells | 0.77M |
| Pour | 0.13M |
| Topple 1 cell | 0.17M |
| Topple 16 cells | 0.80M |
| Topple 512 cells, every cell of a colour | 22.3M |
| `unstable`, reading 1,024 cells | 39.0M |

A toppling call costs 0.12 million, and each cell it topples about 43 thousand
more. Nearly all of that is reading the cell, at about 38 thousand a read: the
five integers a toppling writes cost little. So `unstable`, a view that reads
every cell, costs more than toppling half of them. A client whose node caps
views lower can read `row`s, at 1.2 million each, and pick out the unstable
cells itself. `topple_gas(cells)` and `POUR_GAS` are about twice what was
measured. No call's stack goes past 12 KiB of the guest's default 30, and the
contract's code is 24 KB. A second guest test pours onto a 9 × 9 pile and
topples it until it is stable, and requires it to end in the reference pile.

## Why one colour a block

Two neighbours hold six grains each. Toppled one at a time, the first gives the
second a grain, the second topples and gives one back, and each ends with
three: neither can topple again.

Suppose both colours could topple in one block, and two transactions each
toppled both cells. Each transaction topples the first cell, takes four grains
and gives the second one, then topples the second, takes four and gives the
first one back. Each cell is down three, in each transaction: six between them,
which is just what each cell began the block with. So the runtime admits both,
and both cells end empty, after two topplings each. No order of topplings can
do that: the second toppling of either cell needs a grain that only the second
toppling of the other could give it.

The runtime checks a block's takings from each cell against what the cell
began the block with. It cannot know that a transaction's taking from one cell
was paid for by grains that same transaction gave it. With one colour a block,
no transaction gives a toppling cell anything: its neighbours are the other
colour, and do not topple in this block. Every toppling then spends grains its
cell held when the block began (or that a pour put there, which needs nothing
to have happened first), and the runtime's check is exactly the rule of the
pile.

The rule is by block, not by call, because one transaction can make several
calls. `topple` skips cells of the other colour rather than refusing them, so a
toppler can name every unstable cell and let the block decide which topple.

`neighbours_cannot_topple_on_each_others_grains` sets this up. With the rule,
one transaction lands and the cells end with three each.

## The same pile in any order

A legal toppling takes four grains from a cell that has them. Dhar showed that
from any pile, every sequence of legal topplings that ends in a stable pile
ends in the same one, with each cell toppled the same number of times. Pours
only add grains, so a toppling that was legal stays legal after a pour, and
pours can always be moved ahead of topplings. So once everyone stops pouring
and the pile settles, it is the pile the pours make, stabilized in any order.

Each block on chain is a legal step: every cell of the block's colour that
topples spends grains it began the block with (see above), and the runtime
admits no more topplings of it than those grains allow. Which transactions
land, in what order, and who topples which cells, changes how fast the pile
settles, not where.

The number of topplings is fixed too. `totals().topplings` after the crowd
tests equals the reference's count exactly.

## Topplers and the pot

Every grain costs `price` in the currency, and all of it goes to the pot.
Toppling a cell pays the toppler `share_ppm` millionths of the pot as the block
began. A toppler names cells, and is paid for each that topples.

`initialize` requires `share_ppm × (cells of one colour) ≤ 1,000,000`. A cell
topples in at most one transaction a block, and only one colour topples, so a
block pays out at most the whole pot, even if every cell of the colour topples
in it, split among any number of topplers. The pot's payments are takings from
an `NNInt` too, and the runtime checks them the same way.

The share sets how fast the pot pays out. At the largest share, a block that
topples every cell of a colour takes the whole pot; a share an eighth of that
takes at most an eighth of the pot a block, and leaves the rest to pay for the
rest of the avalanche.

Toppling is a race. Anyone can watch for unstable cells (`unstable` returns
them as a set) and name them. Topplers that name the same cell in one block
conflict, and only the first lands; topplers that split the pile between them,
say by rows, all land.

Pouring a grain onto a cell with three makes a toppling, and avalanches can make
many. So a toppler could pour to make work for itself. That is fine: it pays the
price of each grain into the pot, and only real topplings are paid. A pot that
pays a toppling more than a grain costs draws such pourers, whose grains and
topplings draw it back down.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Toppling a cell on grains it does not have | Each cell is an `NNInt`, and a toppling takes from it without checking. The runtime admits a block's takings only up to what the cell held when the block began. | `two_topplings_of_one_cell_in_one_block_conflict`, `a_pour_makes_no_room_for_another_toppling_in_its_block` |
| Toppling on grains a toppling gave in the same block | Only one colour topples in a block, so no toppling cell gains grains from a toppling in it. | `neighbours_cannot_topple_on_each_others_grains`, `a_cell_topples_in_the_blocks_of_its_colour` |
| Being paid twice for a cell | A cell's second toppling in a block is left out, with its payment. | `two_topplings_of_one_cell_in_one_block_conflict` |
| A pile that depends on who wins races | The abelian property: every order of legal topplings ends in the same pile. | `a_crowd_ends_in_the_same_pile_whatever_the_order`, `a_crowd_on_a_wider_pile_ends_in_the_same_pile_too`, `the_middle_of_the_pile_makes_the_picture` |
| Draining the pot | Payments are a share of the pot as the block began, and a block's shares add to at most one. The pot is an `NNInt`, so the runtime would refuse more anyway. | `a_block_pays_out_no_more_than_the_pot` |
| Pours and topplings blocking each other | Pours only add. Topplings only take from the cells they topple, and add to others. | `a_crowd_pours_onto_one_cell_in_one_block`, `topplings_of_different_cells_land_together`, `a_pour_and_a_toppling_of_one_cell_share_a_block` |
| Storage griefing | `initialize` creates every item the pile will store, and the founder pays for them. Pours and topplings only rewrite them. | `pours_and_topplings_store_nothing`, `the_founder_pays_for_the_pile_at_its_start` |
| Heavy calls | A pile is at most 32 × 32. A toppling call does fixed work for each cell it names, and the caller names them. `unstable` reads every cell once. | RV32 tests |
| Integers that overflow | A pour adds at most 2³² grains, and `price` is checked so that its payment fits. A cell would need 2⁹⁵ pours to overflow. | `a_pour_is_onto_the_pile_and_of_some_grains`, `terms_are_checked` |
| An admin | There is none. The founder starts the pile, and has no power over it after. | |

What it does not protect against:

- **A pile that never settles.** Pours keep coming as long as anyone pays for
  them, and a cell that topples now may be unstable again next block. The pile
  is only ever stable between pours.
- **Slow avalanches.** A cell topples at most once every two blocks, and an
  avalanche crosses the pile a cell at a time. A large pour onto a large pile
  takes hundreds of blocks to settle.
- **The block producer.** It picks which of two conflicting topplers lands, and
  so who is paid.
- **The currency is trusted.** A token that refuses transfers stops pours and
  paid topplings.
- **Dust.** Payments round down, so the pot keeps a few units no toppling can
  take.

## Try a change

1. In `topple`, delete the check that skips cells of the other colour. Run
   `cargo test -p sandpile neighbours`. The second toppler's transaction lands
   (`expected a conflict, got Ok`), and both neighbours end the block empty.
   The crowd tests fail too, sooner: with both colours toppling, one call can
   topple more cells than the share was sized for, and is owed more than the
   pile holds.
2. In `topple`, write what is left of the cell with `set`, instead of taking
   the grains with `inc`: `let left = self.grains(cell) - THRESHOLD * times;`,
   then `self.cells.at_mut(&cell).set(left);`. Run
   `cargo test -p sandpile two_topplings`. Both topplers set the same value, and
   identical sets merge, so both land and both are paid. The neighbours each get
   two grains while the cell gives up only four's worth: the pile has grains
   nobody poured. A pour in the block of a toppling now conflicts with it, too.
