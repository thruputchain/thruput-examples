# Equal shares: a grants round where every group spends its share

A grants round has a budget, a list of projects, and voters who say which
projects they want. Most rounds fund the projects with the most votes until
the money runs out. Then a group with 51% of the votes can fund its own
projects first, and spend the whole budget before anyone else's project comes
up.

This round uses the Method of Equal Shares instead. Each voter gets a share of
the budget in proportion to their stake, and a project is bought by its
supporters out of their shares. A group with 51% of the stake spends 51% of
the budget. The other 49% spends the rest on the projects it wants. Several
cities use this rule for their participatory budgets; see
[equalshares.net](https://equalshares.net).

Funders put money into the budget, and voters lock a stake token behind a
ballot: the set of projects they approve. When the round closes, anyone runs
the tally. It buys projects by Equal Shares and pays each one its cost. Then
voters take their stake back, and funders take back their part of what was not
spent.

What makes it a Thruput example:

- **Ballots merge.** A ballot is a counter: the stake behind one set of
  projects. A vote adds its stake to the counter for its set, and additions
  merge, so thirty voters land in one block, on the same ballot or on others.
- **The tally runs on chain.** With ten projects there are 1,023 possible
  ballots. The tally reads all of their counters and runs Equal Shares on them
  in one transaction, for at most 49 million gas. That cost does not depend on
  how many people voted.
- **Splitting a stake gains nothing.** Voters with the same ballot always pay
  alike, so the method counts only the stake behind each ballot. Splitting a
  stake between ten addresses that cast the same ballot changes nothing.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/mes.rs`](src/mes.rs) | The Method of Equal Shares, in fixed point, with stakes. Pure, and usable off chain. |
| [`src/implementation.rs`](src/implementation.rs) | The round: funding, votes, the tally, withdrawals, and refunds. |
| [`tests/mes.rs`](tests/mes.rs) | Worked examples, and a check against a floating-point version. |
| [`tests/test.rs`](tests/test.rs) | The round, natively. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | Gas for the largest tally, in the RV32 guest. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p equal-shares --locked
```

Expected: **28 tests pass**, and 4 RV32 tests are ignored.

[`tests/mes.rs`](tests/mes.rs) (10) checks the method itself. A majority spends
only its share. Projects that two groups both approve are cheapest. A
supporter who cannot pay the price pays what they have left. What nobody can
afford is left over. A group whose projects cost exactly its share buys them
all, and with a unit less it buys less. The method also gives the same results
as a floating-point version, written separately, on 2,000 random rounds.

[`tests/test.rs`](tests/test.rs) (18) runs the round. It starts once, on terms
it can run. Twenty funders land in one block, and so do thirty voters. Voting
again moves a voter's stake. Two votes, or two withdrawals, by one voter in one
block conflict, and so do two tallies. The round closes for funding and voting.
The 51% majority example from above runs end to end. Splitting a stake changes
nothing. Funders share what was not spent. The stake token may be the currency.
Callers pay for what they store.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p equal-shares
thruput test -p equal-shares
```

They run, in the RV32 guest, with stake behind every one of the 1,023 ballots
of ten projects:

| Run | Gas |
| --- | ---: |
| Tally: same stake on every ballot, all ten bought | 45.7M |
| Tally: varied stakes and costs, all ten bought | 45.9M |
| Tally: costly projects, four bought | 49.1M |
| Move a vote to another ballot | 0.13M |
| `approvals`, which reads every ballot | 39.6M |

About 40 million of each tally is reading the 1,023 counters. The method
itself takes 6 to 10 million. `TALLY_GAS` is 75 million, and the stack stays
under 7 KiB of the guest's 30. The contract is compiled for size
(`opt-level = "s"` in the workspace `Cargo.toml`): its code is 48 KiB, where at
the default level it is within 6 KiB of the chain's 64 KiB cap.

## The method

Say the budget is 1,000 and there are ten projects, each costing 100. Voters
with 51 of the 100 units of stake approve projects 0 to 5. Voters with the
other 49 approve projects 6 to 9.

Each unit of stake gets an equal share of the budget, 10, so the majority's
share is 510 and the minority's 490. A project's supporters split its cost
evenly per unit of stake. Each of the majority's projects costs it 100 / 51,
about 1.96 a unit. Each of the minority's costs it 100 / 49, about 2.04 a unit.
The method buys the cheapest project per unit first, and repeats:

| Order | Project | Price a unit | Majority has left | Minority has left |
| ---: | --- | ---: | ---: | ---: |
| | | | 510 | 490 |
| 1–5 | 0, 1, 2, 3, 4 | 1.96 | 10 | 490 |
| | 5 | | can't pay 100 | |
| 6–9 | 6, 7, 8, 9 | 2.04 | 10 | 90 |

Nine projects are bought, and 100 goes back to the funders. Most-votes-first
would buy projects 0 to 5 before any of 6 to 9, and with a budget of 600 it
would buy only those six. With a budget of 600, this round buys three of the
majority's projects and two of the minority's.

The full rule:

- A supporter pays the price per unit of their stake, or all they have left if
  that is less. The others make up the difference. The price of a project is
  the lowest at which its supporters can pay its cost this way.
- If the supporters cannot pay the cost even with all they have, the project
  stays unbought. Shares only shrink, so it stays unbought.
- Among the projects that can be bought, the cheapest per unit goes first. A
  tie goes to the project with more stake behind it, and then to the lower
  index.
- The method stops when no project can be bought. What no group could afford is
  refunded to the funders, in proportion to what they put in.

This is the rule of Peters and Skowron (2020) with approval utilities, weighted
by stake. Groups of voters who agree get projects in proportion to their
stake. Equal Shares often leaves money unspent, and the cities that use it add
a completion step that spends more. This round refunds the rest instead.

### On chain

[`mes.rs`](src/mes.rs) keeps a ballot's share per unit of stake in fixed point.
The scale is chosen so that a share fills 127 bits, so every product of a share
and a stake fits a `U256`. Rounding goes the voters' way: a share rounds up,
and a price rounds down. So rounding never stops a group buying what its share
pays for exactly. The scale keeps all the rounding under one unit of the
currency, so the projects bought never cost more than the budget.

A ballot pays the price of each bought project it supports, until it runs out.
So what it has left depends only on which bought projects it supports. The
method keeps the price of each bought project, in two tables of 32 entries,
instead of a balance for each ballot.

To find a price, the method needs a project's supporters in order of what they
have left. It keeps every ballot in one list in that order. A purchase takes
the same price from each supporter, so the supporters stay in order among
themselves. One merge puts them back among the rest, and no project's
supporters need sorting. The ballots' stakes take 16 KiB of the guest's 64.

## The round

| Call | Who | When |
| --- | --- | --- |
| `initialize(terms, projects)` | The founder, in the deploying transaction | Once |
| `fund(amount)` | Anyone | Before the close |
| `vote(ballot, stake)` | Anyone | Before the close |
| `withdraw()` | A voter | Before the close, or after the tally |
| `tally()` | Anyone, with `TALLY_GAS` | Once, after the close |
| `refund()` | A funder | After the tally, once |

A ballot is a `u32` of bits, bit `j` for project `j`, and approves at least one
project. All of a voter's stake stands behind their latest ballot. Voting again
moves it there, and may add more. Funding and voting close at `terms.closes`,
and the tally counts what stood then: once the round closes, nobody can
withdraw until the tally. The stake token may be the currency; the budget and
the stakes are counted apart.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A majority taking the whole budget | Equal Shares: each group spends only its own share. | `a_majority_spends_only_its_share` |
| Sybil voters | Weight is stake, which the tally counts by ballot. Splitting it between addresses changes nothing. | `splitting_a_stake_changes_nothing` |
| Borrowed stake | A stake is locked from the vote until the tally, so a loan for one block cannot vote. | `the_round_closes_for_funding_voting_and_withdrawing` |
| Flooding the tally | The tally reads one counter per ballot, at most 1,023, however many vote or how. Its gas is bounded and measured. | RV32 tests |
| Moving or taking stake twice | A vote and a withdrawal write the voter's vote exclusively. Two alike from one voter in one block would otherwise both land, and move or pay out other voters' stake. | `two_votes_by_one_voter_in_one_block_conflict`, `two_withdrawals_by_one_voter_in_one_block_conflict` |
| Paying a project twice | The outcome is written exclusively, so of two tallies in one block, one lands. | `the_tally_runs_once_after_the_close` |
| A refund twice | A refund takes the funder's whole contribution, and two in one block do not both fit. | `two_refunds_to_one_funder_in_one_block_conflict` |
| Rounding | Shares round up and prices down, so a group buys what its share pays for exactly, and the scale keeps all rounding under a unit, so the projects bought never cost more than the budget. A budget past 2¹²² is tallied as 2¹²² − 1. | `groups_buy_exactly_what_their_shares_pay_for`, `the_widest_numbers_fit` |
| Storage griefing | A non-refundable item fee in native tokens for each item a caller stores: a funder's first contribution, a voter's first vote and its ballot's counter, and a counter a vote moves to. The founder pays for the round's own items. | `callers_pay_for_what_they_store`, `the_largest_item_fits_the_fee` |

What it does not protect against:

- Votes are public, and Equal Shares is not strategy-proof. A voter who waits
  until just before the close can see the counters and adjust. Commit-reveal
  or encrypted ballots would hide them.
- Stake is not a person. A round weights voters by the tokens they lock, like
  most on-chain governance.
- The founder chooses the projects, their costs and their recipients. Funders
  and voters see them before they commit anything.
- Refunds round down, and the remainder stays in the contract.
- The currency and the stake token are trusted, like the tokens of any round.

## Try a change

1. In `a_majority_spends_only_its_share`, give each of the seven minority
   voters a stake of 8 instead of 7, and predict the outcome before you run
   `cargo test -p equal-shares --test test majority`. The minority now has 56
   of 107 units of stake, so its projects cost less per unit than the
   majority's. Its four projects go first, then four of the majority's, and 200
   is left over: `[6, 7, 8, 9, 0, 1, 2, 3]`.
2. In `vote`, write the vote with `set` instead of `set_exclusive`, and run
   `cargo test -p equal-shares --test test two_votes`. Alice's two identical
   votes now both land, because identical writes do not conflict. Her stake
   moves twice, and Bob's stake moves with it.
