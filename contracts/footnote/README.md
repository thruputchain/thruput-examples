# Footnote: notes shown only when people who usually disagree agree

An organizer starts a board with a reward for each helpful note, and adds
members. Until the end, members write short notes about posts, claims or links,
and rate each other's: helpful, somewhat helpful, or not helpful. After the
end, anyone closes the board. The close fits **Community Notes' bridging
model** to every rating, and pays the reward to the author of each note that
raters on *both* sides of the crowd's main divide find helpful.

Counting votes rewards whoever has the most friends. Community Notes, the
fact-checking notes on X, decides differently: it explains every rating as
`mean + i_u + i_n + f_u f_n`, where the factors `f_u` and `f_n` place raters
and notes on whatever axis most divides the raters, and the note's intercept
`i_n` is what is left: how helpful raters find it whichever side they are on.
A note is shown when its intercept is high and its factor small. Support from
one side alone is explained by the factor, however loud that side is. The
algorithm is open source, but it runs on X's servers. Here the chain runs it,
on every rating, and nobody can adjust a note's status.

What makes it a Thruput example:

- **A matrix factorization in a close.** The largest board has 256 members
  rating 64 notes: 16,320 ratings. The close fits the model to all of them,
  with 24 sweeps of alternating least squares in fixed point, in 129 million
  gas in the RV32 guest. That is an eighth of the billion a transaction may
  use. Gas has no price on Thruput; the closer needs only the capacity their
  unlocked native tokens back.
- **Every member rates in the same block.** A member's ratings are two bits a
  note, all in one cell of their own. No two members' ratings touch the same
  cell, so 64 members' ratings land in one block in the tests.
- **Locks only where equal writes would hurt.** Two different writes to one
  key conflict anyway. A rating needs no lock, since rating twice is rating
  once. Adding a member and closing do: there, two equal writes in one block
  would both land, and give two members one number, or pay every reward twice.
- **The order cannot matter.** The fit is a function of the ratings, and its
  sums are exact integers. The same ratings in three orders close with the same
  scores, to the last bit.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/bridging.rs`](src/bridging.rs) | The model, the loss, and the fit: alternating least squares, and the moves between sweeps that make it converge in a dozen. |
| [`src/implementation.rs`](src/implementation.rs) | The board: members, notes, ratings packed two bits a note, the close, and the rewards. |
| [`tests/bridging.rs`](tests/bridging.rs) | The fit against floating point, and what it finds on two-sided crowds. |
| [`tests/test.rs`](tests/test.rs) | The board, including the same-block cases. |

`bridging.rs` is pure: a client depends on the crate and computes the same
scores off the chain.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p footnote --locked
```

Expected: **34 tests pass**, and 2 RV32 tests are ignored.

[`tests/bridging.rs`](tests/bridging.rs) (14) checks the model. The fixed-point
fit is within `10^-6` of the same fit in `f64` on tables of up to 256 raters,
and more sweeps change nothing a status depends on. Every sweep lowers the
loss. Without the moves between sweeps, 24 sweeps are still `10^-4` off; with
them, `10^-6`. Raters in another order give the same notes to the last bit. On
four two-sided crowds, notes both sides like are helpful, notes neither likes
are not, and notes one side likes are neither. The factor finds the sides
without being told them. A note every member of the larger side rates helpful,
and the other side never rates, is not helpful, even five to one. One side
turning on a note the other likes stops it being helpful, but cannot make it
not helpful. The most lopsided tables stay in range.

[`tests/test.rs`](tests/test.rs) (20) runs the board. Two sides of twenty rate
eight notes: only the note both like is paid, and the organizer gets back the
rest. A brigade of thirty earns nothing. Every helpful note is paid in full,
whatever the others score. All 64 members' ratings land in one block. A
member's two different ratings in one block conflict and one lands; the same
rating twice lands as one. Two members added in one block, two notes written,
or two closes, conflict on an exclusive lock and one lands, so every reward is
paid once. The same ratings in three orders close alike. Ratings can change
until the end. Only members write and rate, not their own notes, within their
share and the board's. The organizer sets the roster, of at most 256.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p footnote
thruput test -p footnote
```

They run the largest board, 256 members and 64 notes, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| A rating | 0.17M |
| A member rating 63 notes in one transaction | 3.8M |
| The standings, nothing rated: reading 256 rows | 10.1M |
| The standings, 16,320 ratings | 128.6M |
| The close: those standings, 64 scores, and 8 rewards | 129.2M |

A fit costs about the same for any ratings of one number, so this is the
costliest. Paying all 64 notes would bring a close to about 133 million:
`CLOSE_GAS` is 200 million. The second test checks that the guest's scores are
the host's, bit for bit. The deepest stack a call reaches is 6.7 KiB of the
guest's 30, and the fit's working memory, about 13 KiB, fits the guest's heap.
The code is 49 KiB, under the 64 KiB cap, optimized for size.

## The model

[`bridging.rs`](src/bridging.rs) fits the model as Community Notes'
open-source scorer does, by minimizing

```text
avg (r_un - mean - i_u - i_n - f_u f_n)^2
    + 0.15 (mean^2 + avg_u i_u^2 + avg_n i_n^2)
    + 0.03 (avg_u f_u^2 + avg_n f_n^2)
```

with ratings `r` of 0, 1/2 and 1. A note is **helpful** with five ratings or
more, an intercept of at least 0.40 and a factor smaller than 0.50; **not
helpful** with an intercept of at most `-0.05 - 0.8 |factor|`; and otherwise
**needs more ratings**.

Intercepts cost five times what factors do. Take a note that one side rates
helpful and the other does not rate at all. Explaining it with the note's
factor, times the raters' factors, costs a fifth of explaining it with its
intercept. So the factor takes it, however many of that side rate it. Each
penalty is on an *average*, which keeps raters' factors on the scale of notes'
however many more raters there are. On sums, raters' factors shrink as raters
are added, until an intercept is the cheaper explanation after all.

The mean and the two kinds of intercept share the ratings' overall level. A
note's intercept is how much more helpful raters find it than they find notes
in general, and a helpful rating counts for more from a rater who rarely gives
one. The thresholds are set for a crowd that finds most notes not helpful.

The fit alternates: each rater's intercept and factor are a two-by-two ridge
regression on the notes they rated, then each note's on its raters, then the
mean. The model has directions that change no prediction: add `c` to every
rater's factor and take `c f_n` from every note's intercept, move `e` from
every rater's intercept to the mean, or scale one side's factors up and the
other's down. Alternating steps creep along them. So each sweep ends by moving
to the cheapest point on each, in closed form. A dozen sweeps reach the
optimum on the tables the tests try; the fit takes 24.

The arithmetic is fixed point with 24 fractional bits. Every parameter is
clamped within 4, so a row's sums fit `i64`, which the 32-bit guest multiplies
in a few instructions; the two-by-two solves are in `i128`. The loss is not
convex. On a board where each rater rates only a few notes, it can have more
than one minimum, and the fit starts from fixed note factors, so the result is
still a function of the ratings alone.

## One block, many members

A member's row is a `u128`: two bits for each of the 64 notes, zero for not
rated. Rating writes the row back with the note's two bits changed. Rows are
by member number, in an `Array`, so the close reads every rating in 256 reads.

A member's two ratings in one block each write the row from the same start.
If they differ, the writes conflict (`ValueMismatch`), and one lands. If they
are the same rating, a retry say, the writes are equal, and equal writes do
not conflict: both land, and the row is what one would have written. So the
row is written with `set`, not `set_exclusive`.

The board's counts are different. Two members added in one block would both
take the next number and write the same board. Both would land, and two
members would share a row. The board is written with `set_exclusive`, so one
lands. Writing a note is the same, for the note's number.

## The close

After the end, anyone may close. The close reads every row, fits the model,
writes each note's score, and pays the reward to each helpful note's author.
The organizer gets back the rewards of the notes that are not helpful, and of
the notes that were never written.

Two closes in one block would both find the board open and write the same
scores. The board is written with `set_exclusive`, so one lands, and each
reward is paid once. A rating and a close cannot share a block: a rating needs
the block's time before the end, a close at or after it.

`standings` gives the same scores while the board is open, as a read anyone can
simulate for free.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A majority, or a brigade, making its own note helpful | Support from one side is explained by the factor, not the intercept | `a_brigade_earns_nothing`, `a_brigade_cannot_make_its_note_helpful` |
| One side sinking a note the other likes | Opposition from one side is explained by the factor too: the note needs more ratings, not "not helpful" | `one_side_cannot_sink_a_note_the_other_likes` |
| Authors sinking each other's notes for a bigger share | Each helpful note earns a fixed reward, not a share of a pot | `every_helpful_note_is_paid_in_full` |
| Rating your own note | Refused | `members_do_not_rate_their_own_notes` |
| Filling the board with junk notes | Members only, a share of notes each, and a cap on the board | `notes_are_limited` |
| Two members given one number | The board is written exclusively | `members_are_numbered_one_a_block` |
| Paying a reward twice | The board is written exclusively at the close | `two_closes_in_one_block_pay_once` |
| The proposer reordering ratings | Sums are exact, so the fit depends on the ratings alone | `the_order_of_the_ratings_does_not_matter` |
| The organizer withdrawing the rewards | A reward for every note the board takes is paid in at the start, and returned only by the close | `a_board_nobody_rated_returns_every_reward` |
| Unbounded storage or work | At most 256 members and 64 notes. A member stores one row of ratings; a note, itself and its score | `the_roster_is_the_organizers` |
| Overflow | Parameters clamp within 4; a row's sums fit `i64`, the solves `i128` | `the_most_lopsided_tables_stay_in_range` |
| A close too costly to run | 133 million gas at the most ratings, under `CLOSE_GAS` and a seventh of a transaction's limit | `what_rating_and_closing_cost` (RV32) |

On a network that prices storage, the contract pays for its own items: send its
address native tokens before deploying it, for the board, an item for each
member, a row for each member who rates, and two items for each note.

What it does not protect against:

- **The organizer picks the members.** Bridging stops a faction, not a
  sock-puppet army that rates like both sides. The roster is public, and every
  rating, but a roster of the organizer's friends is still theirs.
- **Collusion across the divide.** Members from both sides who agree to rate
  each other's notes helpful look like exactly what the model rewards.
- **Bribes.** Ratings are public, so a briber can check them.
- **A crowd with no divide.** The factor takes whatever most divides the
  raters. If they do not split, it takes something else, such as how strict
  they are, and the statuses mean less.
- **Relative intercepts.** A note stands out by being rated above notes in
  general. On a board where every note is excellent, fewer are helpful.

## Try a change

In `add_member`, write the board with `set` instead of `set_exclusive`, and
rerun. `members_are_numbered_one_a_block` fails: the second member lands too,
with no conflict, and has the first's number.

Then put it back, and in `bridging.rs` make `FACTOR_PENALTY` equal to
`INTERCEPT_PENALTY`. `a_brigade_cannot_make_its_note_helpful` fails, and so does
`only_notes_both_sides_like_are_helpful`: with factors as costly as intercepts,
a note one side likes is helpful. (`the_fit_matches_floating_point` fails too,
since its floating-point reference keeps the old penalty.)
