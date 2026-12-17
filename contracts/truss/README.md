# Truss: a contest the chain judges, and can prove won

A founder poses a problem: carry these loads to these pins, with joints only
at the nodes of a grid, using as little material as possible. Anyone may
answer with a design, a truss of bars between joints, and the contract checks
that it carries the loads and works out how much material it takes. Anyone may
also answer with a proof that no design can take less than some amount: a
field of imagined moves of the grid's nodes, which the contract checks too.

The contest keeps the lightest design and the highest bound. The bound can
never pass the design. When the two meet, the chain has proved that the
design is the lightest there is, and at the close it pays the prize in full.
Short of that, it pays the fraction the bound certifies.

This is the problem Michell posed in 1904, and that structural engineers solve
by layout optimization: a linear program whose variables are the forces in
every bar the grid allows. A design is a solution of it; a field is a solution
of its dual. The example is about that pattern as much as about trusses:
**an optimization solved off the chain, with both sides of the answer checked
on it.**

What makes it a Thruput example:

- **Half a million inequalities in one call.** A design may join any two
  nodes, so a field must be checked for every pair: 523,776 of them on the
  largest grid, 32 by 32. That takes 43 million gas, under a twentieth of the
  billion a transaction may use. Gas has no price on Thruput: the prover pays
  nothing for it, and needs only the capacity their unlocked native tokens
  back.
- **Physics in exact integers.** Bars carry force densities, not forces, so a
  bar's direction and its volume need no square root, and equilibrium is
  checked exactly. Nothing rounds, so nothing can be argued about.
- **Two records that share a block.** The lightest design and the highest
  bound are separate values: a design and a bound land in one block. Two
  designs in one block both write the design record, and one lands.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md)
first. [Canary](../canary/README.md) uses the same commit-and-reveal.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/site.rs`](src/site.rs) | The problem: a grid, pins, and loads. |
| [`src/design.rs`](src/design.rs) | A design's volume: force densities, equilibrium at every joint, and `Σ |q| · L²`. |
| [`src/field.rs`](src/field.rs) | A field's bound, why it bounds every design, and the check of every pair of nodes. |
| [`src/implementation.rs`](src/implementation.rs) | The contest: commitments, records, and the payout. |

The first three are pure: a client depends on the crate and runs the same
checks off the chain before it submits anything.

## Run

Complete the [setup](../../README.md#setup). From the repository root,
without a node or npm:

```sh
cargo test -p truss --locked
```

Expected: **25 tests pass**, and 2 RV32 tests are ignored.

[`tests/statics.rs`](tests/statics.rs) (8) runs the checks with no contract:
the bracket below, the knight's move, the largest grid, and every way a site,
a design or a field is refused. `no_field_bounds_above_any_design` builds 400
random sites, designs and fields, and finds every accepted bound at or below
every accepted volume.

[`tests/test.rs`](tests/test.rs) (17) runs the contest: records taken and
refused, the knight's field refused, commitments, a copy that loses to its
original, records in one block, the close, the payout, and storage fees.
Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p truss
thruput test -p truss
```

They run, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| Start a contest | 0.13M |
| Submit the bracket's two bars | 0.13M |
| Submit a design of 512 bars and 256 joints, the most | 0.44M |
| Submit a field on 32 by 32 nodes, checking 523,776 pairs | 43.3M |
| Refuse a field on 32 by 32 that would not take the record | 0.33M |

`SUBMIT_DESIGN_GAS` and `SUBMIT_BOUND_GAS` are about twice the costliest. The
largest field is 8 KiB of moves, and decodes and runs within the guest's
64 KiB. The contract's code is 45 KiB.

## A design

A design lists joints, at nodes of the grid, and bars between them. A bar from
joint `a` to joint `b` has a force density `q`: it pulls `a` toward `b` with
the force `q · (b − a)`, a tension of `q` times its length. A negative `q`
pushes: the bar is in compression.

The design carries its loads when, at every joint that is not a pin, the pulls
of its bars and its load add up to zero. Made of a material that carries one
unit of force on each unit of cross-section, a bar of length `L` carrying
`|q| · L` has volume `|q| · L²`, and `L² = dx² + dy²` is an integer. So the
design's volume is `Σ |q| · (dx² + dy²)`, exactly. The densities share a
denominator, `scale`.

The tests' bracket is a weight of 3 hung two units from a wall, with pins one
unit above and one below it:

```text
  2  P . .      P: a pin
  1  . . W      W: the weight, 3 down
  0  P . .
     0 1 2
```

The lightest design is two bars from the weight straight to the pins: the
upper one pulls and the lower one pushes, each with density 3/2. Each is `√5`
long and carries `3/2 · √5`, so each has volume `3/2 · 5`, and the two have 15.
A detour through (1, 2) carries the weight too, with 17.

## A field

A field moves every node of the grid by some `u(p)`, holding the pins still.
For any design in equilibrium, the work its loads do through the moves equals
the work its bars do:

```text
Σ_loads  f · u(p)  =  Σ_bars  q · (b − a) · (u(b) − u(a))
```

If the field stretches or squeezes no pair of nodes by more than
`|b − a|²`, each bar's term is at most its volume, so the loads' work is at
most the design's volume. That holds for every design on the grid: the work is
a lower bound. This is weak duality, and [`src/field.rs`](src/field.rs)
derives it.

On the bracket, a shear that moves each node down by twice its distance from
the wall proves 12: it strains bars at 45 degrees as much as it may, and the
two bars are not at 45 degrees. The best field, which a linear program finds,
proves 15:

```text
  y = 2   (0, 0)   (1, -2)   (0, -4)
  y = 1   (0, 0)   (0, -2)   (0, -5)     the weight's node moves down 5:
  y = 0   (0, 0)  (-1, -2)   (0, -4)     3 · 5 = 15
          x = 0    x = 1     x = 2
```

So two bars are the lightest bracket on this grid, and the chain knows it.

### The knight's move

Checking neighbors is not enough. On the tests' anchor, a pin at (0, 0) and a
pull of (2, 1) at (2, 1), a single tie carries the pull with volume 5. The field
`u(x, y) = (x + y, x − y)` stretches no pair of neighbors too much, nor any
pair two apart in a line. But it stretches the knight's move from (0, 0) to
(2, 1) by 7, where 5 is allowed, and it would prove a bound of 7: above a design
that exists. The contract checks every pair, and refuses it.

That is why a field costs a step for every pair of nodes, and why the grid is
capped at 1,024 nodes: half a million pairs.

## The contest

1. The founder deploys the contract and starts it with a site and terms in one
   transaction, putting up the prize in an ERC20 currency.
2. A contestant commits to an entry:
   `SHA-256(domain ‖ contest ‖ contestant ‖ salt ‖ digest)`, where the digest
   covers the whole design or field. See `commitment`, `design_digest` and
   `field_digest`. The commitment pays an item fee.
3. In a later block, the contestant submits the entry with the salt. The
   contract checks the commitment, then the entry, and takes the record if the
   entry beats it: a lighter design, or a higher bound. An entry as good as the
   record takes it if its commitment is older, so a copy never beats its
   original.
4. At the close, anyone settles. The contest pays `prize × bound / volume`, the
   designer `design_share` parts in 10,000 of it and the prover the rest, and
   gives the founder back what is left.

Designers lower the volume and provers raise the bound. Both raise the
fraction paid, and when they meet it is all of it.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A false bound | Every pair of nodes is checked, not only neighbors, in exact integers. | `a_false_bound_is_refused`, `a_field_that_every_neighbor_passes_can_fail_a_knights_move`, `no_field_bounds_above_any_design` |
| Copying an entry from a waiting transaction | Commit and reveal. Of two entries as good as each other, the one committed first holds the record, so the original takes it back. | `a_copy_never_beats_its_original` |
| Making an original look late | A commitment keeps the block it was first made in. Making it again stores and costs nothing. | `making_a_commitment_again_changes_nothing` |
| Burning gas on doomed fields | A field's bound is computed from its loads and compared with the record before any pair is checked. | `a_field_that_would_not_take_the_record_is_not_checked`; 0.33M gas in the RV32 test |
| Heavy calls | The caller's own gas, bounded: 1,024 nodes, 512 bars, 256 joints. | RV32 tests |
| Overflow | The bounds on grids, loads, densities and scales keep every sum below 2^61 and every product of a comparison below 2^110. | `the_largest_grid_is_proved_too`, `ratios_compare_by_value` |
| Storage griefing | A commitment, the only item a contestant stores, pays a non-refundable item fee. A record is overwritten in place. The founder pays for the contest's own items. | `callers_pay_for_what_they_store`, `the_item_fee_covers_a_commitment` |
| A founder who takes the prize back | The prize is held from the start, and only `settle` pays it, after the close. | `the_prize_pays_what_the_bound_certifies`, `without_a_proof_the_founder_has_the_prize_back` |
| Paying twice | The settlement is written with `set_exclusive`. | `the_close_ends_entries_and_starts_the_payout` |
| Two records in one block | Each kind of record is one value, so one lands. The other, still a record, lands next block. A design and a bound share a block. | `two_records_in_one_block_conflict`, `a_design_and_a_bound_share_a_block` |

What it does not protect against:

- A submission held out of its block, by congestion or a producer, until the
  close. Commit and reveal stops copying, not censorship.
- A copy improved a little, which beats its original. In an open contest that
  is an improvement.
- A linear-program solver. On a grid this size one finds both the lightest
  design and the best field, and the contest pays whoever runs it first.
  Larger grids and many loads make that harder, not impossible.
- An item fee set too low, or a currency that misbehaves: both are the
  founder's choice.

What the model leaves out: it is plastic design for one load case, with one
strength in tension and compression. A long bar in compression buckles before
it yields, a real truss carries its own weight and more than one load, and two
bars that cross here need no joint. Each would make the problem harder to state
as a linear program, and duality is what lets the chain prove a design the
lightest.

## Try a change

1. In `Field::check`, check only nearby pairs: at the top of the inner loop,
   after `dx` and `dy`, add `if dx.abs() > 1 || dy.abs() > 1 { continue; }`.
   Run `cargo test -p truss knight` and `cargo test -p truss false_bound`. The
   knight's field now passes, and proves 7 on a site where a tie of 5 stands.
2. In `commit`, delete the early return for a commitment already made. Run
   `cargo test -p truss commitment_again`: Mallory makes Alice's commitment
   again, and moves it to a later block. A copy committed in between would now
   hold the record against her.
3. In `submit_bound`, move `field.check` above the comparison with the record.
   Run `cargo test -p truss not_checked`: a field that cannot take the record
   is now refused as `Overstrained`, after its pairs, instead of for nothing.
