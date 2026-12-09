# Dilemma: Axelrod's tournament, and its ecology, run by the chain

Two players each choose to cooperate or to defect. Whatever the other does,
defecting pays more, yet two defectors do worse than two cooperators. That is
the prisoner's dilemma. Played once, defection wins. Played over and over, with
no end in sight, cooperation can pay.

In 1980 Robert Axelrod asked game theorists to send him strategies for the
repeated game, and played them against each other in a round robin. The
shortest entry won: Tit for Tat, which cooperates first and then does whatever
the other player did last. Axelrod then ran an *ecology*: generations in which
each strategy's population grows with what it scores against the population.
Strategies that prosper by exploiting others die out once their victims do, and
Tit for Tat won again.

This contract runs that tournament, with a prize. Entrants commit to strategies
as small state machines and pay an entry fee. Once entries close, they reveal
their machines. Then one call plays every machine against every other, runs the
ecology, and pays the pool out in proportion to each machine's population at
the end. Nobody judges the entries and nobody needs to be trusted to run them.

What makes it a Thruput example:

- **The whole tournament in one transaction.** Sixty-four entries play 2,080
  matches of up to 1,000 rounds, then up to 1,000 generations of the ecology:
  270 million gas at the most the terms allow, which one transaction may use.
- **A rush for seats that merges.** An entry takes a seat from a
  `CapacityConstraint`, adds its fee to a `Balance`, and inserts its ticket in a
  retro-causal queue (`RCQ`). It reads none of them, so a crowd of entries lands
  in one block, and the runtime refuses only the ones that would overfill the
  seats. Nobody wins a seat by paying for a place in the block.
- **Reveals in parallel.** A reveal writes only its own entry's machine, so the
  whole field reveals in one block.
- **Results anyone can check.** The game is a module of pure functions. A
  client runs the same code off the chain, to try a machine before entering it
  or to check the payouts.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.
[Canary](../canary/README.md) uses the same commit and reveal for its claims.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/game.rs`](src/game.rs) | Machines, matches, the round robin, the ecology, and the split of the pool. Pure, and usable off chain. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: entries, seats, the queue, reveals, and settlement. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p dilemma --locked
```

Expected: **33 tests pass**, and 1 RV32 test is ignored.

[`tests/game.rs`](tests/game.rs) (15) runs the game alone. The classic matches
score as Axelrod counted them. Tit for Tat never scores more than the machine it
plays, yet wins a field of eight classic strategies, in the round robin and in
the ecology. Always Defect wins a round robin against Always Cooperate and Tit
for Tat, grows for two generations, and dies out. With noise, Pavlov beats Tit
for Tat in at least 90 of 100 draws of it. The ecology keeps its population,
and the split pays out the pool to the last unit.

[`tests/test.rs`](tests/test.rs) (17) runs the contract. A tournament runs
from entry to payout. Sixty-five entrants rush sixty-four seats in one block:
sixty-four land, and the runtime refuses the last. Sixty-four reveal in one
block. Only the committed machine reveals, and a copied commitment reveals
nothing. An unrevealed entry forfeits its fee, and if nobody reveals, the
organizer gets the pool. Of two seals or two settlements in one block, one
lands. The contract pays what a client computes off the chain. Entrants pay for
what they store.

[`tests/test_rv32.rs`](tests/test_rv32.rs) (2) runs in the RV32 guest. One test
checks that the costliest settlement runs every generation it may; it needs no
guest, and runs under `cargo test` too.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p dilemma
thruput test -p dilemma
```

It plays whole tournaments in the RV32 guest, and checks that the guest's
standings are the ones the host computes:

| Settlement | Gas |
| --- | ---: |
| 8 classic strategies, 200 rounds, no noise, the ecology to its end | 1.57M |
| 64 entries, 200 rounds, 1% noise, no ecology | 42.0M |
| 64 entries, 200 rounds, 1% noise, 1,000 generations | 125M |
| 64 entries, 1,000 rounds, 1% noise, 1,000 generations: the most the terms allow | 269M |

A round costs about 55 gas, and 95 with noise; a generation of sixty-four
machines, about 82,000. Entering costs 0.16M, revealing 0.16M, and sealing
sixty-four entries 0.17M. No call's stack goes past 22 KiB of the guest's
default 30, and the contract's code is 45 KiB of the chain's 64 KiB cap.

## A machine

A strategy is a machine with 16 states that starts in state 0. Each round it
plays its state's move, then moves to the state its table gives for the move
the other player made. Tit for Tat takes two states:

| State | Move | After a cooperation | After a defection |
| ---: | --- | ---: | ---: |
| 0 | cooperate | 0 | 1 |
| 1 | defect | 0 | 1 |

A [`Machine`](src/game.rs) is three tables of 16 bytes: `moves`,
`on_cooperate` and `on_defect`. A machine that needs fewer states leaves the
rest unreachable. The tests' classic strategies are in
[`tests/common/mod.rs`](tests/common/mod.rs): Always Cooperate, Always Defect,
Tit for Tat, Suspicious Tit for Tat, Tit for Two Tats, Grim, Pavlov and an
alternator.

## A tournament

| Step | When | Who | What |
| --- | --- | --- | --- |
| `enter` | Before `entries_close` | Anyone, while seats are left | Commits to a machine, takes a seat, and pays the entry fee into the pool. |
| `fund` | Before `reveals_close` | Anyone | Adds to the prize. |
| `seal` | From `entries_close` | Anyone, once | Numbers the entries in the queue's order. |
| `reveal` | After the seal's block, before `reveals_close` | The entrant | Reveals the machine and the salt. |
| `settle` | From `reveals_close` | Anyone, once | Plays the tournament, runs the ecology, and pays out the pool. |

An entrant commits to
`SHA-256(domain ‖ tournament ‖ entrant ‖ salt ‖ machine)`: see `commitment`.
The commitment names the entrant, so nobody else can reveal it, and the salt
keeps a machine from being found by trying them all.

### The matches

Each pair of revealed machines plays one match, and each machine plays one
against its twin, as in Axelrod's tournaments. A round pays Axelrod's points:

| | The other cooperates | The other defects |
| --- | ---: | ---: |
| **Cooperate** | 3, the reward | 0, the sucker's payoff |
| **Defect** | 5, the temptation | 1, the punishment |

A match lasts `rounds` rounds. A machine counts at most 16, so in a longer match
no machine knows which round is the last.

With `noise` above zero, each move slips to the other move with that chance, in
basis points. A machine does not know its own move slipped. Noise is what the
real world adds, and it changes who wins: Tit for Tat answers a slip with a
defection, its twin answers that, and the echo goes on until another slip ends
it. Pavlov, which keeps its move after a good payoff and changes it after a bad
one, recovers in two rounds.

The slips are drawn from a seed: the SHA-256 of the tournament's address and
every revealed machine, in entry order. Nobody knows it until the last reveal.

### The ecology

Every revealed machine starts with an equal share of a population of 2³¹. Each
generation, machine `i`'s fitness is what it scores against the population,
`fᵢ = Σⱼ scoreᵢⱼ · xⱼ`, and its next share is

```text
xᵢ' = 2³¹ · xᵢ · fᵢ / Σₖ xₖ · fₖ
```

rounded down. This is the discrete replicator dynamics of Axelrod's ecological
tournament. The shares sum to at most 2³¹, and a machine whose share rounds to
zero is extinct for good. The ecology stops early once a generation changes
nothing.

### The payout

`settle` pays each revealed entry the pool in proportion to its share at the
end, rounded down, and gives what the rounding leaves to the entry with the
largest share. An extinct machine is paid nothing. With `generations` at 0, the
shares are equal and so are the payouts.

## What the tests show

Eight classic strategies, 200 rounds, no noise:

- **Tit for Tat wins.** It scores the most in the round robin and has the
  largest population at the end. Always Defect, Suspicious Tit for Tat and the
  alternator die out.
- **Tit for Tat never wins a match.** It defects only after a defection, so it
  never scores more than the machine it plays: the test plays it against 2,000
  random machines. It wins the tournament by doing well with everyone.

Always Cooperate, Always Defect and Tit for Tat:

- **The round robin's winner dies out.** Always Defect scores 1,404, Tit for Tat
  1,399, and Always Cooperate 1,200. In the ecology, Always Defect grows for two
  generations, while there are suckers to exploit, then dies out. Tit for Tat
  ends with 79% of the population.

Tit for Tat and Pavlov, at 5% noise:

- **Noise turns Tit for Tat's echoes against it.** Without noise the two tie.
  With it, Pavlov takes over in nearly every draw of the noise: 98 of the
  test's 100.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Tailoring a strategy to the field | Commit and reveal: nobody sees a machine until entries close. | `only_the_committed_machine_reveals` |
| Copying an entry | A commitment names its entrant, so a copy of one can never be revealed. | `a_copied_commitment_reveals_nothing` |
| A race for the last seats | An entry reads nothing another entry writes. The seats are a `CapacityConstraint`, and the runtime admits a block's entries while they fit, whatever their order. | `sixty_five_rush_sixty_four_seats_in_one_block` |
| A field too large to play | At most 64 seats, 1,000 rounds and 1,000 generations, whose settlement the RV32 test measures at 269M gas. `SETTLE_GAS` is about twice that, and within a transaction's billion. | `what_a_tournament_costs` |
| Overflow | A score fits a `u16`, a fitness is under 2⁴⁴, and a share's product under 2¹⁰⁶, as the comments in `game.rs` count. The split never multiplies the pool. | `the_split_pays_out_the_pool_exactly` |
| A guest stack overflow | The scores, 8 KiB, live only in a call that touches no storage. | `what_a_tournament_costs` |
| Paying out twice | The outcome is written with `set_exclusive`: of two settlements in one block, one lands. Two seals conflict the same way. | `two_settlements_in_one_block_conflict`, `two_seals_in_one_block_conflict` |
| An entry that is never revealed | It plays nothing and is paid nothing; its fee stays in the pool. If nobody reveals, the organizer gets the pool. | `an_unrevealed_entry_forfeits_its_fee`, `if_nobody_reveals_the_organizer_gets_the_pool` |
| Rounding | The parts sum to the pool exactly. | `the_split_pays_out_the_pool_exactly` |
| Storage griefing | A non-refundable item fee in native tokens for each of the four items an entry stores, paid when it enters. `item_fee_needed` sizes it for the largest, a ticket, and a test pins that size. The organizer pays for the tournament's own items by sending it native tokens before it starts. | `entrants_pay_for_what_they_store`, `the_largest_item_fits_the_fee` |
| Withdrawn prizes | There is no withdrawal, of a fee or a prize. | |

What it does not protect against:

- **Selective reveals.** Someone who enters several machines under several
  entries can wait for the others' reveals and reveal only the machines that do
  best against them. Each machine held back costs its fee, which stays in the
  pool. Reveals in the last block see only the ones before it.
- **Collusion.** In the 2004 anniversary of Axelrod's tournament, a team from
  Southampton entered sixty machines that recognized each other by an opening
  sequence of moves, after which some sacrificed themselves to the others. The
  same works here, at one fee an entry. It is a strategy like any other, and the
  ecology judges it: the machines that sacrifice themselves die out.
- **The last revealer's choice of seed.** Revealing changes the seed of the
  noise, so the last to reveal chooses between two draws of it, at the cost of
  their fee.
- **One match a pair.** With noise, a match is one draw of the noise, and a
  tournament's ranking can turn on it.
- **Censored reveals.** A block producer can keep reveals out of their blocks.
- **The queue's order within a block.** The runtime orders the entries of one
  block, and the order sets the indices. Without noise, the indices decide only
  who gets the payout's rounding when two shares tie for the largest. With
  noise, they are part of the seed and of each match's draws, so the order of
  the same field can change the scores, the populations and the payouts.
- The currency is trusted, as in any prize.

## Try a change

1. Count the entries in a `Value<u32>` instead of the seats: in `enter`, read
   the count, refuse it at `terms.seats`, and write it plus one. Run
   `cargo test -p dilemma --test test rush`. All sixty-five entries land. Each
   read the count as the block began and wrote that plus one, the same value, so
   the writes merge: the count says one entry came, and sixty-five did. The
   capacity constraint is what lets the runtime count them.
2. In `noise_turns_tit_for_tats_echoes_against_it`, in
   [`tests/game.rs`](tests/game.rs), add `always_defect()` to the field, and
   delete the check that the quiet shares tie, which a defector breaks. Run
   `cargo test -p dilemma --test game echoes`. Pavlov now beats Tit for Tat in
   7 draws of 100: against a defector it cooperates every other round. Then
   replace Pavlov with `tit_for_two_tats()`, which forgives a single defection.
   It beats Tit for Tat in 98.
