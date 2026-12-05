# Hunch: a survey that pays for honest answers

Ask a crowd "Is Philadelphia the capital of Pennsylvania?" and most say yes. The
few who know it is Harrisburg say no. But they also know that most people will
say yes, so a vote gives the wrong answer.

Prelec, Seung and McCoy ([Nature, 2017](https://doi.org/10.1038/nature21054))
fix this with a second question. Ask each person for their answer, and also
for a prediction of how everyone else will answer. Then choose the answer that
is **more popular than predicted**: the *surprisingly popular* answer. Those
who say yes expect yes, and so do those who say no. So "no" appears more often
than anyone predicted, and it wins.

This needs honest answers and honest predictions. Prelec's **Bayesian Truth
Serum** ([Science, 2004](https://doi.org/10.1126/science.1102081)) pays for
them. A respondent gains for an answer that is more common than predicted, and
for a prediction close to the panel's real answers. In a large panel whose
members share a common prior, answering honestly is each member's best reply
when the others answer honestly, even for a member in the minority.

Hunch puts both on chain. A creator asks a panel a multiple-choice question and
puts up a reward. Each panelist commits to an answer and a prediction, and
stakes a bond. Then each reveals. The surprisingly popular answer is the
survey's **verdict**, which other contracts can read. Each bond is paid back,
plus or minus its panelist's truth serum score. In the contract's integer
arithmetic the scores sum to exactly zero, so the bonds pay every panelist, and
no panelist can lose more than their bond.

[Milestone](milestone/src/implementation.rs) uses the verdict. It holds a grant
until a panel decides whether its milestone was met.

Read [Counter](../counter/README.md) first, and
[Voting](../voting/README.md) for tallies that merge.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without a
node or npm:

```sh
cargo test -p hunch -p milestone --locked
```

Expected: **31 tests pass**, and one RV32 test is ignored.

- **The serum** (11): the fixed-point logarithm never decreases and is within
  two units of the true value. The scores match a floating-point transcription
  of Prelec's formula. On random panels, the scores sum to exactly zero and no
  stake takes more than its bond. The surprisingly popular answer beats the
  majority.
- **The survey** (12): a panel of twenty finds Harrisburg, and its pot pays
  them all. Each phase accepts only its own calls. Forty panelists commit in one
  block, reveal in another, and claim in a third. A panelist's second commit,
  reveal or claim in the same block does not land. A bond that is not revealed
  against is shared by the panelists who reveal. Every caller pays for what
  they store.
- **Milestone** (6): a grant goes to its recipient only on a "met" verdict. It
  settles once, after the survey closes.
- **Generated checks** (2): in each crate, the storage roots do not collide.

The expected exceptions can appear in the output; the final result is what
determines success.

To run the compiled contract in the RV32 guest, and see what it costs:

```sh
thruput build -p hunch
thruput test -p hunch -- --nocapture
```

One run with SDK 0.64.0 and CLI 0.48.1, for a survey with eight options and a
panel of 256:

| Call | Gas |
| --- | ---: |
| `create`, 256 panelists | 10.3M |
| `commit` | 254,000 |
| `reveal` | 137,000 |
| `verdict` | 794,000 |
| `claim` | 912,000 |

Only `create` grows with the panel. The other calls are the same for any panel,
and the test checks that each stays under 1.5M.

## Read in this order

| File | What it does |
| --- | --- |
| [`hunch/src/log2.rs`](hunch/src/log2.rs) | Base-2 logarithms of whole numbers by repeated squaring, in units of 2^-32 bits |
| [`hunch/src/serum.rs`](hunch/src/serum.rs) | The truth serum in integers: scores, the bound on a loss, stakes, and the surprisingly popular answer |
| [`hunch/src/implementation.rs`](hunch/src/implementation.rs) | Surveys: a panel, commitments, reveals that add up, the verdict, and claims |
| [`milestone/src/implementation.rs`](milestone/src/implementation.rs) | Grants paid out by a survey's verdict |
| The tests | `hunch/tests/serum.rs` checks the arithmetic, `hunch/tests/test.rs` and `milestone/tests/test.rs` run the contracts natively, and `hunch/tests/test_rv32.rs` measures the RV32 build |

## A survey

1. **Create.** The creator gives the question, two to eight options, the bond,
   the reward, when reveals begin and when the survey closes, and a panel of 1
   to 256 addresses. They pay the reward, and for what the survey stores.
2. **Commit**, until reveals begin. A panelist sends a hash of the contract,
   the survey, their own address, their answer, their prediction and a 32-byte
   salt. They stake the bond, and pay for their entry.
3. **Reveal**, until the survey closes. The panelist sends the response and the
   salt. The contract checks them against the commitment, and checks the
   prediction: at least one basis point for each option, and 10,000 in all.
   Then it adds the response to the tally.
4. **Closed.** `verdict` gives the surprisingly popular answer. It is `None` if
   nobody revealed, or if two answers tie. Each panelist who revealed claims
   their bond, plus or minus their stake, plus an equal share of the reward and
   of the bonds that were not revealed. If nobody revealed, the creator
   reclaims the reward and the bonds.

### The score

Write `x̄ₖ` for the share of the panel that answered `k`, and `ȳₖ` for the
geometric mean of the shares predicted for `k`. A panelist who answered `a` and
predicted `y` scores, in bits:

```text
information  log2(x̄ₐ / ȳₐ)                 above zero for an answer more common than predicted
prediction   Σₖ x̄ₖ · log2(yₖ / x̄ₖ)          zero for a perfect prediction, below zero otherwise
```

The verdict is the answer whose panelists score the most information. In the
test panel, 13 answer yes and predict 75% yes, and 7 answer no and predict 70%
yes. The panel's predictions for no have a geometric mean of 26.6%, but 35%
answer no. A "no" scores
+0.39 bits and a "yes" −0.21. With bonds of 1,000,000, each "no" is paid
21,864 more than its bond and each "yes" 11,774 less, besides its share of the
reward.

The contract never adds up a panelist's score from fractions. It keeps a tally:
how many gave each answer, and the sum of each option's *surprisal*,
`-log2(yₖ)`, over all predictions. The panel size `n` times a score is then a
whole number, made from the tally and one panelist's response
([`Totals::scaled_score`](hunch/src/serum.rs)). This gives two facts, and the
tests check both:

- **The scores sum to exactly zero.** Each option's terms appear once with each
  sign, so every gain is paid by someone else's loss. Stakes are rounded down,
  so they sum to zero or a little less, and the panel's bonds always cover them.
- **No score is below `-(log2(n) + log2(10,000))` bits.** A panelist's own
  answer has a share of at least `1/n`. No prediction gives an option less than
  one basis point. The proof needs only two properties of the logarithm: it is
  zero at one, and it never decreases. The fixed-point logarithm has both, so
  the bound holds exactly. A stake is the bond times the score divided by that
  bound, so no panelist loses more than their bond.

## Milestone

A funder holds native tokens for a recipient until a survey closes. If the
survey's verdict is the option the grant names as "met", the recipient gets
the tokens. Any other verdict, including a tie or no reveals at all, returns
them to the funder. Anyone may settle the grant once the survey has closed.

Every grant uses the Hunch contract fixed when Milestone starts. So a funder
cannot name a "survey" contract of their own that answers whatever they like.
The recipient should check the survey before relying on the grant: whoever
chose the panel chose who decides.

## Why it is a Thruput example

- **Reveals add, and additions merge.** The tally is a set of `Balance`s, and a
  reveal adds to them with `lazy_increase`. A whole panel can reveal in one
  block without conflicts. The test puts forty reveals in one block.
- **One item per panelist.** A panelist's commitment, reveal and claim each
  rewrite only their own entry. Claims pay from the contract's single balance,
  and decreases from the same starting balance merge. Forty claims land in one
  block too.
- **Logarithms a contract can rely on.** Scoring needs logarithms, and a
  contract cannot use floating point that differs across machines. The integer
  logarithm runs the same natively and in the guest. The bound on a loss is a
  proof about its integer outputs, not an assumption about its rounding.

## Incentives, DoS and limits

| Concern | Design | Test |
| --- | --- | --- |
| Copying another's answer | Responses are committed before any is revealed. A commitment names its panelist, so a copied one cannot be revealed | `only_panelists_commit_once_and_reveal_their_own` |
| Guessing a commitment | A response has few possible values, so it is committed with a 32-byte salt | — |
| Withholding a reveal after seeing others | The bond is forfeited, and shared by those who reveal. Revealing always pays at least the share, which is never less than withholding pays | `a_bond_not_revealed_against_is_shared_by_those_who_reveal` |
| Counting a response twice | Commits, reveals and claims rewrite the panelist's entry with an exclusive lock. Of two in one block, one lands | `a_panelist_commits_reveals_and_claims_once_per_block` |
| Paying out more than the pot | The scores sum to exactly zero in integers, and stakes round down | `stakes_never_overdraw_the_bonds`, `the_surprisingly_popular_answer_beats_the_majority` |
| Losing more than the bond | A one-basis-point floor on predictions bounds a loss, and a stake is scaled to that bound | `the_worst_loss_is_less_than_the_bond`, `scores_sum_to_zero_and_stay_above_the_bound` |
| Sybils | The creator fixes the panel at creation, with no duplicates. The panel is public before anyone commits | `terms_and_panels_are_checked` |
| Storage griefing | Each caller pays, at the network's prices, for the items they add. The contract writes its own counter at the start | `callers_pay_for_what_they_store`, `stored_values_fit_their_fees`, `the_funder_pays_for_what_the_grant_stores` |
| Heavy calls | `create` is linear in the panel, at most 256. Every other call is linear in the options, at most 8 | RV32 test |
| The creator taking the pot | A creator can reclaim only if nobody revealed | `a_creator_cannot_reclaim_what_the_panel_earned` |
| A rigged oracle | Milestone asks only the Hunch contract it was started with | by construction |
| Releasing a grant on no verdict | Only the named option releases it. A tie or no reveals returns it | `no_verdict_returns_the_grant` |
| Settling early or twice | The verdict throws until the survey closes, and the settled flag is exclusive | `a_grant_settles_once_after_its_survey_closes` |

### What it assumes

- **The panel answers independently.** The truth serum is not proof against
  collusion. A group that coordinates its answers and predictions can move the
  verdict, and can even profit, at the expense of the honest panelists. The
  creator chooses the panel. Anyone can read it before committing, and should.
- **The panel is large.** Honesty is each member's best reply as the panel
  grows. In a small panel it is a nudge, not a guarantee.
- **Withholding costs a bond, not more.** A group can wait for others' reveals,
  then decide which of its members reveal. Each response it withholds costs its
  bond, less the share of that bond that the group's revealers get back.
- **The bonds match what depends on the verdict.** If a grant that depends on
  the verdict is worth more than the panel's bonds, bribing panelists can pay.
  Size the bonds for what depends on the verdict.
- **Everything revealed is public**: each answer and prediction, and who gave
  them.
- **The question is clear.** An ambiguous question gets an ambiguous verdict.
- **Storage prices hold.** Each contract keeps the network's prices from when it
  started, and Milestone uses Hunch's. If the network raises them, deploy again
  with the new prices.

## Try a change

1. In [`hunch/src/implementation.rs`](hunch/src/implementation.rs), `reveal`
   writes the panelist's entry with `set_exclusive`. Change it to `set`, and run
   `cargo test -p hunch --test test`.
   `a_panelist_commits_reveals_and_claims_once_per_block` fails. Two reveals in
   one block now both land, and the response counts twice. How would counting
   twice change the panelist's own score, and their effect on the verdict?
2. In [`hunch/src/serum.rs`](hunch/src/serum.rs), `scaled_bound` is
   `n * (log2(n) + log2(BASIS))`. Remove `log2(n)`, and run
   `cargo test -p hunch --test serum`. `the_worst_loss_is_less_than_the_bond`
   fails: on a panel of 256, a lone panelist with an answer nobody predicted
   now loses 1.6 bonds. Whose bonds pay the difference?
