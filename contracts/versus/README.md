# Versus: a contest judged two at a time, ranked so order cannot matter

An organizer puts up a prize, adds the entries and the judges, and seals the
roster. Then each judge is shown two entries at a time and says which is
better, or that they tie. Judges do not choose which two: the contract draws
every judge's next pair. When judging ends, anyone closes the contest. The
close reads every verdict, rates the entries by **Colley's method**, and pays
first, second and third place (and so on) their shares of the prize.

Comparing two things is easier and steadier than scoring one alone, so judging
two at a time is common where many judges see many entries: hackathon expos,
design contests, and leaderboards that crowds vote on. What turns the verdicts
into a ranking matters. Elo, the usual choice, moves two ratings with every
verdict, from where the last verdict left them, so the same verdicts in another
order give another ranking. On a chain, the order is the block proposer's to
pick. Colley's method rates the whole table of verdicts at once, so the order
plays no part.

What makes it a Thruput example:

- **Every judge votes in the same block.** A verdict is an addition to one
  mergeable integer, the cell for its pair, and additions to one cell from any
  number of transactions merge. 64 judges, three entries, three cells: all 64
  verdicts land in one block.
- **The order cannot matter.** Colley's ratings are a function of the table,
  and the table is a sum. The same verdicts in three different orders close
  with the same standings, to the last bit. Under Elo, two verdicts, one each
  way, put whoever won last ahead.
- **A linear system solved in a close.** The close reads the table, 2,016
  cells for 64 entries, and solves a 64-by-64 linear system by conjugate
  gradients, exactly in integers. It takes 84 million gas in the RV32 guest,
  under a tenth of the billion a transaction may use. Gas has no price on
  Thruput; the closer needs only the capacity their unlocked native tokens back.
- **Equal writes do not conflict.** So two places need an exclusive lock: a
  judge's count of verdicts, and the close. Without them, a judge could vote
  twice on one matchup, and two closes could pay the prize twice.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.
Voting's totals merge the way the cells here do.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/colley.rs`](src/colley.rs) | Colley's method: the system, why it always has one answer, and the conjugate-gradient solver in fixed point. |
| [`src/implementation.rs`](src/implementation.rs) | The contest: the roster, matchups, verdicts into mergeable cells, the close, and the prizes. |
| [`tests/colley.rs`](tests/colley.rs) | The solver against a direct solve, and the properties the contest relies on. |
| [`tests/test.rs`](tests/test.rs) | The contest, including the same-block cases. |

`colley.rs` is pure: a client depends on the crate and computes the same
ratings off the chain.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p versus --locked
```

Expected: **29 tests pass**, and 2 RV32 tests are ignored.

[`tests/colley.rs`](tests/colley.rs) (9) checks the method. The solver agrees
with Gaussian elimination in floats to within `10^-9` on tables of 2 to 64
entries, up to the 65,536 verdicts a contest can hold, in 15 steps at most.
Ratings average exactly 1/2. A win over a strong entry counts for more than a
win over a weak one. Two entries with mirror-image records tie to the last bit.
Elo, given two verdicts one each way, puts whoever won last ahead; Colley ties
them. The most lopsided tables stay in range.

[`tests/test.rs`](tests/test.rs) (20) runs the contest. Eight entries are
ranked in the order twelve judges prefer, and the top three paid 50%, 30% and
20%. All 64 judges' verdicts land in one block. A judge's two verdicts in one
block conflict, and one lands; so do two closes, and the prize is paid once.
The same verdicts in three orders close alike. A judge cannot vote on any pair
but their own, nor on it shown the other way round, nor for another step, so a
retry that lands a block after the verdict it repeats is refused. Matchups
cover every pair alike. Only judges vote, as often as they may, until the end.
Only the organizer sets the roster, and only until it is sealed. Tied entries
share what the places they span are worth, including two whose equal ratings
the solver's rounding left a bit apart.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p versus
thruput test -p versus
```

They run a contest of 64 entries and 128 judges giving 64 verdicts each, in the
RV32 guest:

| Run | Gas |
| --- | ---: |
| A verdict | 0.09M |
| The standings, no verdicts yet: reading 2,016 cells | 77.2M |
| The standings, 8,192 verdicts, 12 solver steps | 84.0M |
| The close: those standings, and 8 payments | 84.4M |

A solver step costs about half a million gas. At its cap of 128 steps, and
paying 64 tied entries, a close would cost about 150 million: `CLOSE_GAS` is
200 million. The second test checks that the guest's ratings are the host's,
bit for bit. The deepest stack a call reaches is 7.5 KiB of the guest's 30.

## Colley's method

Wesley Colley's method was one of the computer rankings in college football's
Bowl Championship Series. It starts from Laplace's rule of succession: an
entry that has won `w` of `g` games is rated `(1 + w) / (2 + g)`, so that an
entry nobody has judged is rated 1/2, not 0 or 1. Then it counts, for every
game, the opponent's rating in place of the 1/2 an average opponent would have
been. The ratings now depend on each other, and are the solution of one linear
system:

```text
(2 + g_i) r_i - sum_j g_ij r_j = 1 + (w_i - l_i) / 2        for every entry i
```

with `g_ij` the games between `i` and `j`, and a tie counting half a win and
half a loss. One win between two entries rates them 5/8 and 3/8. The matrix is
2 on the diagonal plus a graph Laplacian: symmetric, positive definite, every
eigenvalue at least 2. So the system has exactly one solution whatever the
verdicts, even when one entry has won everything, where a Bradley–Terry fit has
none.

The solver is conjugate gradients, in fixed point with 48 fractional bits. The
matrix's entries are integers, so applying it is exact; the only rounding is
where a vector is scaled by one of the method's two scalars, which treats every
entry alike. That is why mirror-image records tie exactly. Equal ratings can
still come out a few bits apart when the records behind them are not mirror
images: one win over an entry that met nobody else is worth 5/8, and so are two
wins and a tie over another such entry. The solver gets every rating to within
`2^-40`, so the contest counts ratings within `2^-32` of each other (`TIE`) as
a tie. [`colley.rs`](src/colley.rs) gives the bounds that keep every value
within `i128`, with inner products in `I256`.

Colley rates results, adjusted for whom each entry met. It is not a bracket.
In `a_rating_follows_the_whole_record_not_one_meeting`, every verdict goes one
way, so entry 2 beat entry 3 every time they met. But entry 2 met the two
entries that beat everyone more often than entry 3 did, and lost each time, so
it is rated just below 3. Random matchups make such luck small, and even.

## Matchups

A judge's verdict number `step` is on the pair drawn from the SHA-256 of a
domain tag, the contest's seed, the judge's address and `step`. Every pair is
as likely as any other, and either entry may be shown first, so a judge's
leaning toward one side falls on every entry alike.

A judge who could choose pairs could rig a ranking without a single dishonest
verdict: judge their favorite against weak entries, and its rivals against
strong ones. A drawn pair leaves a judge one choice, the verdict.

The organizer reveals the seed when sealing the roster. Before then, nobody
knows anyone's pairs, so nobody could have chosen to judge as an address whose
pairs suited them. A verdict names its matchup, as `next_matchup` gave it: the
judge's step, and the pair in the order shown. So a verdict meant for one
matchup is never counted for another. A retry the judge sent in case the first
was lost is refused once the first lands, even when the judge's next matchup is
the same pair: with two entries, it always is.

## One block, many judges

A cell holds both sides of a pair in one mergeable integer: what the lower
entry took from the higher above bit 32, and the reverse below it. A win adds
2 to its side; a tie adds 1 to each, as one addition. Each side is at most
`2^17`, so neither carries into the other. One cell a pair, not one a side,
halves what the close reads. Adding uses `lazy_increase`, which never reads the
cell, so verdicts from any number of judges, on any pairs, merge.

A judge's count of verdicts is different. Two verdicts by one judge in one
block both read the same count, name the same matchup, and write the same next
count. Two equal writes to a key do not conflict, so both would land, and the
judge would have voted twice on one matchup. The count is written with
`set_exclusive`, and an exclusive write conflicts with any other write to its
key: one of the two lands. Different judges never touch each other's counts.

## The close

After the end, anyone may close. The close reads the table, solves for the
ratings, and orders the entries by rating. Runs of ratings each within `TIE` of
the one before are tied, and listed in the order the entries were added. Place
`k` is worth `prize * weights[k] / sum(weights)`. Tied entries share what the
places they span are worth, equally. What rounding leaves goes back to the
organizer.

Two closes in one block would both find the contest open, and write the same
standings and the same phase. The standings are written with `set_exclusive`,
so one lands, and the prize is paid once.

A vote and a close cannot share a block: a vote needs the block's time before
the end, a close at or after it. So the close counts every verdict.

`standings` gives the same ranking while judging is open, as a read anyone can
simulate for free.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A judge choosing pairs to rig a ranking | Pairs are drawn, from a seed revealed only once the roster is fixed; a verdict must name the judge's own pair | `a_judge_cannot_pick_their_pair`, `matchups_cover_every_pair_alike` |
| A judge voting twice on one matchup | The judge's count is written exclusively, and a verdict names the step it is for | `a_judge_votes_once_a_block`, `a_retry_in_a_later_block_is_refused` |
| The proposer reordering verdicts | Ratings depend on the table alone | `the_order_of_the_verdicts_does_not_matter`, `elo_depends_on_the_order_colley_does_not` |
| Paying the prize twice | The standings are written exclusively | `two_closes_in_one_block_pay_once` |
| The organizer withdrawing the prize | It is taken at the start, and returned only by `cancel`, before the roster is sealed | `the_organizer_can_call_it_off_before_sealing` |
| Unbounded storage or work | At most 64 entries, 256 judges and 256 verdicts a judge. A verdict stores nothing new but the first one on a pair; the table is at most 2,016 cells | `only_judges_vote_and_only_as_many_times_as_they_have` |
| Overflow | 65,536 verdicts at most: `2^17` half-points a side. Ratings stay below `2^15`; the solver's vectors fit `i128`, its inner products `I256` | `the_most_lopsided_tables_stay_in_range` |
| A close too costly to run | 150 million gas at the solver's cap, under `CLOSE_GAS` and a sixth of a transaction's limit | `what_judging_and_closing_cost` (RV32) |
| Ties decided by rounding | The solver rounds every entry alike, and ratings within `2^-32` tie and share their places | `mirror_images_tie_to_the_last_bit`, `equal_ratings_that_round_apart_still_tie`, `entries_that_tie_every_verdict_share_every_place` |

On a network that prices storage, the contract pays for its own items: send its
address native tokens before deploying it, for the contest, an item for each
entry and judge, a cell for each pair a verdict reaches, and the standings.

What it does not protect against:

- **The organizer picks the judges.** The roster is public before the seal, and
  every verdict after it, but a roster of the organizer's friends is still
  theirs. The organizer could also try seeds until the pairs suit them. Trust
  the organizer as much as a hackathon's.
- **Judges who agree beforehand.** Drawn pairs stop a judge choosing whom to
  judge, not what to say. A bloc of judges who always favor one entry still
  moves it up, wherever their draws let them.
- **Bribes.** Verdicts are public, so a briber can check them. A secret ballot
  would need commitments, or encryption.
- **Colley's view of fairness.** It weighs whole records, not head-to-head
  meetings, and gives one rating per entry: it cannot see that A beats B, B
  beats C, and C beats A.

## Try a change

In `vote`, write the judge's count with `set` instead of `set_exclusive`, and
rerun. `a_judge_votes_once_a_block` fails: the second verdict lands too, with
no conflict, and the judge has voted twice on one matchup.

Then put it back, and in `matchup` show every pair lower entry first, whatever
the hash's ninth byte says. `matchups_cover_every_pair_alike` fails. Every
contest still ranks as before, since every judge here is fair; a judge who
leans toward whatever is shown first now always helps the lower entry.
