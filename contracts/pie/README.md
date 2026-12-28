# Pie: a pot its givers split together, where overstating never helps

A giving circle pools its members' gifts and splits the pot among a few
causes. A DAO's members fund a treasury and split it among workstreams. A team
splits a bonus pool among projects. The usual way is to ask everyone for the
split they would like and take the average, weighted by what each gave.

Nobody should answer that honestly. If Ana wants 30% for the food bank, and the
others' average gives it less, her best answer is far more than 30%. Everyone
who thinks it through does the same, and the average becomes a contest of
exaggerations, won by whoever guesses best how far the others will go.

Pie splits the pot by medians instead. It uses the **Independent Markets**
mechanism of Freeman, Pennock, Peters and Wortman Vaughan (*Truthful
aggregation of budget proposals*, Journal of Economic Theory, 2021), with each
token given as a voter. Each giver gives tokens and names the split they would
like, in whole percents. When giving closes, anyone settles, and the pot is
paid out:

- **Saying what you want is your best move.** Measure a split by how far it
  is from yours: how many percent would have to move to turn one into the
  other. No answer but your own ever brings the split nearer yours, whatever
  the others say. The tests check every split in whole percents on small pots,
  and hundreds of exaggerations and other lies on large ones. Payments are
  whole units of the token, so in tokens a lie can come out nearer, but by
  under two units a recipient.
- **One cause each is fair.** When every giver backs a single cause, each cause
  gets exactly what was given for it, as if each had given to it directly.
- **Agreement is respected.** Givers who agree get the split they agree on.
- **Every token is a vote, and no vote is free.** A giver's weight is what
  they gave, and gifts are final. Splitting a gift among many accounts changes
  nothing, and borrowed tokens leave with the gift. A recipient that gives to
  the pot to back itself gets back no more than it gave.

What makes it a Thruput example:

- **A crowd gives at once.** The pot keeps a count for each recipient and
  percent: the weight of the givers who give that recipient exactly that
  percent. A gift adds to one count for each recipient it gives anything, and
  a change of mind takes from the old counts and adds to the new. The counts
  are `Balance`s, whose additions and subtractions merge, so every giver in a
  block lands, in any order, and the counts come out as if they had come a
  block at a time. In the tests, 32 givers change their splits while 32 others
  give, in one block, in either order.
- **Settling reads at most 100 counts, however many gave.** The split asks for
  a recipient's counts only up to the level the recipient reaches, and the
  levels add up to at most 100. So the cost of a settlement depends on the
  pot's shape, not its crowd: about 4.9M gas in RV32 at eight recipients, a
  two-hundredth of a transaction's billion.
- **Locks only where a repeat would count twice.** A giver's record is written
  exclusively, since two gifts from one giver in one block would each take the
  gift before them out of the counts. Two alike would write equal records,
  which merge, and both would commit. The settlement is written exclusively
  too: two settlements in one block would each find the pot unpaid. The counts
  take no lock.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/split.rs`](src/split.rs) | The split: the mechanism, in multiplications and comparisons. |
| [`src/implementation.rs`](src/implementation.rs) | The pot: giving, changing your split, and settling. |
| [`tests/split.rs`](tests/split.rs) | The split against its definition, and why it is worth using. |
| [`tests/test.rs`](tests/test.rs) | The pot, including the same-block cases. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | The RV32 artifact, at the most recipients. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p pie --locked
```

Expected: **29 tests pass**, and 1 RV32 test is ignored. It takes about half a
minute, most of it in the tests that try every lie.

[`tests/split.rs`](tests/split.rs) (11) checks the split on its own. On 2,000
random pools of every size, it gives the shares its definition does, by a route
that shares no code with it, and they add up to exactly 100%. On 300, every
share is the paper's median of the voters' asks and its phantoms, with each
token a voter. On two recipients and on three, no giver gains by saying any
other split: every split in whole percents is tried. On 300 random pools of up
to eight recipients, no giver gains by overstating, by moving a little or a lot
between recipients, or by saying something at random. Givers who agree get their
split. With one cause each, each cause gets what was given for it. On 2,000
random pools, no recipient that gives to the pot gets back more than it gave.
The README's circle is solved, and the mean of the same splits pays Ana to lie.
However many gave, a settlement reads at most 100 counts.

[`tests/test.rs`](tests/test.rs) (18) runs the pot with an ERC20. The README's
circle is paid 300, 300 and 600, and Ana's lie moves the pot away from her.
Three accounts giving 200 each weigh what one giving 600 does. Half of 64 givers
change their splits while the other half give, in one block, committed in either
order, and the pot comes out as one transaction a block would leave it. A second
gift moves everything given, and so does a resplit. Two gifts from one giver in
one block conflict, while two in one transaction add up. Giving closes, and
settling opens, on the second. A pot is settled once, whether two transactions
or one ask. The payments add up to the pot, each within a unit of its exact
share, so that rounding wins a lie under two units a recipient. An empty pot
settles to nothing, and tokens sent without `give` stay unpaid. Splits, gifts
and terms are checked.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p pie
thruput test -p pie
```

It runs 64 givers on eight recipients, each giving, changing their split and
giving again, a block each, and settles the pot. It runs the same gifts on the
native build, checks that both pay the same to the unit, and prints the gas of
each call:

| Call | Gas |
| --- | --- |
| `give`, first | 0.82M |
| `resplit` | 0.91M to 1.02M |
| `give`, again | 1.03M to 1.14M |
| `quote` | 4.81M |
| `settle` | 4.93M |

A gift that changes a recipient's percent writes two of its counts, and one
that leaves it alone writes the same count twice, which is why a resplit's
cost varies. The test checks that no gift costs more than `GIFT_GAS` (2.5M)
and no settlement more than `SETTLE_GAS` (10M).

## How the split works

A recipient's **demand** at a level `x` is the weight of the givers who ask
for more than `x` percent for it. Pick a **rate** `r`, in percent per token.
Each recipient's share is the least `x` with `x ≥ r · demand(x)`: a share
rises while the givers who want it higher carry enough weight. Raise `r` from
zero until the shares add up to 100%.

The circle in the tests:

| Giver | Gives | Food bank | Library | Park |
| --- | --- | --- | --- | --- |
| Ana | 400 | 30% | 20% | 50% |
| Ben | 200 | 50% | 0% | 50% |
| Cy | 600 | 0% | 30% | 70% |

At a rate of 1/24 percent per token:

- **Food bank: 25%.** Ana and Ben, 600 tokens, ask for more than 25%, and
  600 / 24 is 25.
- **Library: 25%.** Only Cy, 600 tokens, asks for more than 25%: Ana asks for
  20%. 600 / 24 is 25.
- **Park: 50%.** All 1,200 tokens ask for at least 50%, and 1,200 / 24 is 50.
  Only Cy's 600 ask for more, and 600 / 24 is less than 50, so it stops there.

That makes 100%, and the pot of 1,200 is paid 300, 300 and 600.

The mean of the same splits is 18⅓ / 21⅔ / 60. If Ana says 65 / 15 / 20
instead, the mean becomes exactly 30 / 20 / 50, what she wants: the lie pays.
Under Pie, the same lie moves the pot to 30 / 30 / 40. That is 20 percent from
what she wants, against 10 if she tells the truth.

[`split::solve`](src/split.rs) finds the rate by sweeping it upward. As the
rate rises, each share either rests at a whole level or rises toward the next
at `r` times its demand. The sweep visits the rates where some share changes
course, in order, and stops on the stretch where the shares reach 100%. There,
the resting shares hold whole levels, and the rising shares split what is left
in proportion to their demand. So the answer is exact, and nothing is rounded
until the pot is paid in tokens. The sweep compares rates by multiplying in 256
bits, and never divides.

With each token a voter, this is Independent Markets exactly. The paper's
phantoms sit at multiples of the rate, and each share is the median of the
voters' asks and the phantoms. The paper proves that no voter gains by lying
alone. A giver here is as many voters as tokens they gave, who lie together,
so the tests check givers of every weight directly.

## Calls

- `initialize(terms)`: in the deploying transaction. The terms name the token,
  two to eight distinct recipients, the time giving closes, and `min_gift`.
- `give(amount, split)`: gives `amount` from the caller, on an allowance, and
  backs `split` with everything the caller has given.
- `resplit(split)`: backs `split` instead, with everything given.
- `settle()`: from the close, once, by anyone. It pays every recipient, and
  returns and stores the `Settlement`.
- `quote()`, `pot()`, `gift_of(giver)`, `settlement()`, `terms()`: views.
  `quote()` is what settling now would pay.

## Incentives, DoS and limits

| Concern | Design | Test |
| --- | --- | --- |
| Overstating, to pull the pot your way | The split is by medians: no answer beats your own | `naming_your_ideal_is_your_best_move`, `no_lie_helps_on_two_or_three_recipients` |
| Many accounts, one giver | Weight adds up, so splitting a gift changes no count | `splitting_a_gift_among_accounts_changes_nothing` |
| Borrowed tokens, or a whale at the close | Gifts are final: weight costs what it weighs | No call gives a gift back |
| A recipient backing itself | Gets back no more than it gave | `giving_to_yourself_returns_at_most_the_gift` |
| Tokens sent without `give` | Back nothing, and are not paid out | `tokens_sent_directly_carry_no_weight` |
| Two gifts from one giver in a block | The giver's record is exclusive | `a_giver_gives_once_a_block` |
| Paying the pot twice | The settlement is exclusive, and checked again in its own transaction | `a_pot_is_settled_once`, `one_transaction_settles_once` |
| A gift and a settlement at the close | A block has one timepoint: a gift needs it before the close, a settlement at or after | `settling_opens_as_giving_closes` |
| A settlement too costly | At most 100 counts and eight backings read, and eight transfers, however many gave | `solving_reads_at_most_a_hundred_counts`, guest test |
| Spam | `min_gift`; a gift writes at most four cells a recipient, at the giver's cost, and makes no other call cost more | guest test |
| Rounding | The shares are exact. Payments are whole units by the largest remainder method, each within a unit of its share, so a lie gains under two units a recipient | `rounding_is_all_a_lie_can_win`, `the_payments_add_up_to_the_pot` |

Removing any of these locks or guards fails the test beside it.

What Pie does not protect against:

- **Other tastes.** The guarantee is for givers who measure a split by how many
  percent would have to move. It says nothing about a giver who cares only
  about one recipient's share, say.
- **Coalitions.** The guarantee is for each giver alone. Givers who agree to
  lie together are not ruled out from gaining together.
- **Money is weight.** One token, one vote: who gives more weighs more.
- **The recipients.** They are fixed at the start, and Pie does not vet them.
- **Whole percents.** A split cannot ask for 2.5%.
- **Rounding.** Payments are whole units, so in a pot of a few units a lie
  can move a unit the liar's way. Use a token whose unit is worth little, and
  a `min_gift` of many units.
- **Tokens sent without `give`.** They stay in the contract for good. Paying
  them out would let a recipient give a little to steer a lot.
- **The token.** It must behave as an ERC20.

## Try a change

In `the_circle_in_the_readme` in [`tests/test.rs`](tests/test.rs), let Ben
give 400 instead of 200. Before you run it, work out by hand the rate that
fills the pot and what each cause is paid. Then change the expected payments,
and check your answer.
