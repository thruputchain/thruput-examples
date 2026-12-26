# Brier: a forecasting pool where the honest forecast is the best bet

Will it rain on the festival? Will the bridge reopen by June? Which of five
designs will the jury pick? A crowd's forecast of questions like these is
worth having, but asking for it is hard. A survey pays a careful forecast what
it pays a guess. A prediction market pays for accuracy, but someone has to fund
the market maker, and a trader needs someone to take the other side.

Here each forecaster seals a **forecast**, a chance for each outcome, and
wagers on it. Once the outcome is known, each forecast is scored by the
quadratic rule that Glenn Brier proposed for weather forecasts in 1950. Each
is paid back its wager, plus or minus the wager times how far its score was
above or below the **crowd's**: the forecasts' average score, weighted by
wager. This is the weighted-score wagering mechanism of Lambert et al.,
*Self-financed wagering mechanisms for forecasting* (EC 2008). It has four
properties that matter on a chain:

- **The truth is the best bet.** Whatever the others forecast, a forecaster
  expects to be paid the most by forecasting what they believe, up to under a
  unit of rounding.
- **It pays for itself.** The payouts add up to the wagers. There is no
  market maker, no subsidy and no house.
- **Names do not matter.** One forecaster under two names is paid what one
  name is.
- **The crowd's forecast comes free.** It is the forecasts averaged by wager,
  which the contract shows as they are revealed.

What makes it a Thruput example:

- **A payout needs a few sums, and a reveal only adds to them.** A forecast's
  score is linear in its chance of the outcome and in the sum of the squares of
  its chances. So the crowd's score, for any outcome, follows from what was
  wagered, the chances of each outcome weighted by wager, and the sums of
  squares weighted by wager. These are `Balance`s that every reveal adds to,
  and additions merge, so a crowd reveals in one block. A claim reads them and
  its own entry, and nothing else: no forecast is ever read twice, sorted or
  looped over. In the tests, 64 forecasters commit in one block, reveal in
  another and claim in a third.
- **The order cannot matter.** Sums are the same in any order, so who is paid
  what depends on the forecasts, never on the order they were revealed in.
- **The last entry goes to one commit.** The count of open entries is a
  `Balance` that commits only subtract from. In a block, the runtime admits
  no more of them than the count held at the block's start.
- **Equal writes merge, so three calls take a lock.** A commit, a reveal and
  a claim each take an exclusive lock, because sending one twice in a block
  would otherwise take a wager twice, count a forecast twice, or pay a claim
  twice. A resolution takes none: two of the same outcome change nothing, and
  two of different outcomes conflict.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/score.rs`](src/score.rs) | How a forecast scores, the sums, and what each forecast is paid. A client computes the same off the chain, with the `software-arithmetic` feature. |
| [`src/implementation.rs`](src/implementation.rs) | The pool: entries, committing, revealing, resolving and claims. |
| [`tests/score.rs`](tests/score.rs) | The mechanism's properties, and why forecasts are sealed. |
| [`tests/test.rs`](tests/test.rs) | The pool, including the same-block cases. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p brier --locked
```

Expected: **27 tests pass**, and 1 RV32 test is ignored.

[`tests/score.rs`](tests/score.rs) (10) checks the mechanism on hundreds of
random pools of two to eight outcomes. A forecaster expects less from every
forecast but the one they believe. With tiny wagers, a forecast can aim at
the rounding instead, and win under a unit, but never more. Splitting a wager between two names
changes the payout by at most a unit of rounding. The payouts add up to what
the pool took in, less under a unit an entry. When everyone agrees, everyone
gets their wager back. The sums give every forecast's score. Then two tests
show why the forecasts are sealed and the unrevealed are forfeited, below.

[`tests/test.rs`](tests/test.rs) (17) runs the pool with an ERC20. A
forecaster of 90% rain takes from one of 20% when it rains, and every token
wagered is paid out. The crowd's forecast and each entry's quotes follow the
reveals. A wager never revealed goes to those that were. With no reveals, or
no resolution, every wager comes back. 64 forecasters commit, reveal and
claim in one block each. Opposite reveal orders pay alike. A commit, a
reveal or a claim sent twice in one block lands once, and two commits racing
for the last entry leave one standing. A reveal must open its own
commitment, in time, with a whole forecast.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p brier
thruput test -p brier
```

It runs a pool of 32 forecasters on a question of eight outcomes, the most a
pool takes, each wagering the most an entry may. The guest pays what the
scoring module computes natively, and keeps less than a unit an entry:

| Call | Gas |
| --- | ---: |
| A commit | 0.21M |
| A reveal | 0.47M |
| A claim | 0.32M |

None of these grows with the number of entries. A reveal adds to one sum for
each outcome, and a claim reads the one for the outcome that happened.

## How it works

**The score.** A forecast `p` gives each outcome a chance in basis points,
adding up to `P` = 10,000. If outcome `ω` happens, it scores

```text
score = 2·P·p[ω] + P² − Σ p[k]²
```

This is `2P²` less `P²` times the Brier score: from 0, for all of the chance on
another outcome, to `2P²`, for all of it on this one. A forecast of 90% rain
scores 0.99 of the best if it rains, and 0.19 if it does not. The score is
*proper*: a forecaster who believes `q` expects the most from forecasting `q`.

**The payout.** Each revealed forecast, with wager `m`, is paid

```text
payout = m · (1 + F/M) + m · (score − crowd) / 2P²
```

where `crowd` is the revealed forecasts' average score weighted by wager, `M`
what they wagered, and `F` what was wagered on forecasts never revealed. The
payouts add up to `M + F`, the whole pool. A forecast's own score counts in the
crowd's, but with a weight below one, so a higher score always pays more, and
the truth is still the best bet.

Forecasters of 90%, 60% and 20% rain, each wagering 1,000, score 0.99, 0.84
and 0.36 of the best if it rains. The crowd scores 0.73, and they are paid
1,260, 1,110 and 630.

**The sums.** Summed over the revealed forecasts, the score is

```text
Σ m·score = 2·P·Σ m·p[ω] + P²·Σ m − Σ m·Σ p[k]²
```

So the contract keeps `Σ m`, `Σ m·p[k]` for each outcome, and `Σ m·Σ p[k]²`.
A reveal adds to them. A claim reads them for the outcome that happened.

**Committing.** A forecaster takes an entry, theirs and numbered as they
choose, and posts a [`commitment`](src/implementation.rs): the SHA-256 of the
pool, the forecaster, the entry's number, the forecast and a random salt. The
wager and a **fee** come from the forecaster. The fee goes to the creator,
who funds the pool's storage.

**Revealing.** Once committing ends, anyone who knows the salt reveals the
forecast. The contract checks that it opens the entry's commitment and adds it
to the sums. `crowd()` shows the crowd's forecast so far, and `quote(entry,
outcome)` what an entry would be paid if an outcome happened.

**Resolving.** Once revealing ends, the **resolver** named in the terms says
which outcome happened. If it does not by `resolve_end`, the pool is void.

**Claims.** Once resolved, each entry claims its payout: nothing if it was
never revealed. If the pool is void, or nothing was revealed, each entry gets
its wager back. Anyone may claim for anyone; the payout goes to the
forecaster.

## Incentives, abuse and limits

| Concern | Design | Test |
| --- | --- | --- |
| Forecasting other than what you believe | The quadratic score is proper, and a payout rises with its own score | `the_truth_is_the_best_bet` |
| Copying the crowd at the last moment | Forecasts are sealed until committing ends, and bound to their forecaster. If they were public, forecasting their average would pay whatever happened: the score is concave, so the average scores at least the crowd's | `copying_the_crowd_would_win_whatever_happens`, `a_copied_commitment_cannot_be_revealed` |
| Sealing every answer, then revealing the one that suits | A wager not revealed is lost, to the forecasts that were revealed: not to the creator or the resolver, who might have sealed it. What it forfeits is worth more than the choice | `sealing_every_answer_and_revealing_one_never_pays`, `wagers_not_revealed_go_to_those_who_reveal` |
| One forecaster under many names | The payout is linear in the wager, and the crowd's score does not depend on how wagers are split | `splitting_a_wager_changes_nothing` |
| Aiming at the rounding | Payouts round down, so with tiny wagers a lie can win back what rounding cost the truth: under a unit, never more. Use a currency whose unit is worth little | `rounding_is_all_a_lie_can_win` |
| Paying out more than the pool holds | Payouts round down; the payouts add up to the pool, less under a unit an entry | `the_pool_pays_out_what_it_took_in`, `the_better_forecast_takes_from_the_worse` |
| A resolver who never resolves | After `resolve_end` the pool is void, and every wager comes back | `a_pool_nobody_resolves_returns_every_wager` |
| A commit, reveal or claim sent twice in a block | Exclusive locks | `a_retried_commit_lands_once`, `an_entry_revealed_twice_in_a_block_counts_once`, `an_entry_is_claimed_once` |
| Commits racing for the last entry | The open count is a `Balance`, and the runtime keeps it at or above zero | `the_last_entry_goes_to_one_commit` |
| Taking every entry to keep forecasters out | Every entry pays the fee, revealed or not. Set it so that taking every entry costs more than spoiling the pool is worth | |
| Overflow | `MAX_ENTRIES` entries of at most `MAX_WAGER` keep every sum below `2^123`, and a payout is computed with a 256-bit product | `guest_a_pool_of_the_largest_forecasts` |
| Unbounded work | At most eight outcomes, and no call reads more than its own entry and the sums | `guest_a_pool_of_the_largest_forecasts` |
| Storage | Entries are bounded, so the creator funds them up front: at most fourteen items, and one an entry. Claims delete the entries | |

What it does not protect against:

- **The resolver.** It is trusted to say what happened. A resolver that also
  forecasts can choose the outcome its forecast favours. Name one with nothing
  at stake, or a contract that reads an oracle.
- **News before revealing ends.** Committing should end before anything is
  known about the outcome, and revealing too. A forecaster who sealed every
  answer and learns the outcome while revealing can reveal the right one. That
  still never pays, since the wagers they forfeit are worth at least what the
  right one wins, but it should not be a choice they have.
- **Risk.** The truth is the best bet for a forecaster who cares about the
  expected payout. One who would rather not risk much is better off near the
  crowd.
- **A reason to enter.** The pool pays for itself, so it is zero-sum: the
  forecasters who beat the crowd are paid by those it beat. It draws those who
  think they know better. A sponsor who wants more forecasts can pay each
  forecast more, in proportion to its wager, without changing which forecast is
  best.
- **What a wager shows.** Wagers are public when committed, and a large one
  says its forecaster is confident.
- **Rounding.** Payouts round down, and under a unit an entry stays in the
  contract. With tiny wagers, that unit is worth aiming at: believing 50-50
  against a forecaster sure of the other outcome, at a wager of 1 each, the
  truth expects half a unit and copying them a whole one. Use a currency whose
  unit is worth little, and a `min_wager` of many units.
- **The question.** The contract keeps only the hash of the question and how
  it resolves. Publishing the text is up to the creator.

Chen et al., *Removing arbitrage from wagering mechanisms* (EC 2014), describe
the copying trade above, and a mechanism without it. Sealing the forecasts is
the simpler remedy here.

## Try a change

In `reveal`, in [`src/implementation.rs`](src/implementation.rs), change
`set_exclusive` to `set`, and rerun `an_entry_revealed_twice_in_a_block_counts_once`.
Both reveals now commit: they write the same entry with the same value, and
equal writes merge. The forecast is added to the sums twice, and the pool
counts 200 revealed where 100 was wagered.

Next: [Prediction markets](../prediction-market/README.md) for forecasts
priced by trading instead of scored, or [Waitlist](../waitlist/README.md) for
a fee that concurrent callers share.
