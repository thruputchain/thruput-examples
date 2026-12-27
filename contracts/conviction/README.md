# Conviction: a treasury that funds what its members keep wanting

A community has a treasury, and its members want to fund things from it: a
grant, a bounty, a server bill. Voting on each request in rounds has known
problems. A vote counts the tokens held at one moment, so tokens borrowed for
that moment count as much as tokens held for years, and a whale who turns up
in the last block decides it. Rounds also make everyone wait for the next one,
and most members skip most votes.

**Conviction voting**, proposed by Michael Zargham and run by 1Hive, has no
rounds and no snapshot. Members **stake** tokens on the proposals they support,
for as long as they like, and move them whenever they change their minds. Each
proposal's **conviction** grows toward the stake behind it, closing half the
gap every **half-life**, and fades the same way when stake leaves. A proposal
is paid as soon as its conviction reaches a **threshold** that rises with the
share of the treasury it asks for:

- **Time, not timing.** Conviction is stake times time. Tokens staked for a
  block count for almost nothing, and a whale who arrives late waits a
  half-life like everyone else.
- **Bigger asks need more.** A small request needs a set share of everyone's
  stake; asking for half the most one may needs four times that; asking for
  the most, or more, never passes.
- **Opposition is staking elsewhere.** The threshold scales with all the stake
  held, so stake on other proposals raises the bar for each one.
- **No rounds.** A proposal is paid the moment it has enough, by anyone.

What makes it a Thruput example:

- **Decay that merges.** Conviction is a sum over every stake of a term that
  decays with the stake's age, so it looks as if a proposal must remember every
  stake's time. It need not: measured on a clock that doubles every half-life,
  conviction follows from two sums, the stake and what the stakes earn by the
  time the proposal closes. A stake adds to both and a withdrawal subtracts from
  both. These are `Balance`s, and additions merge, so a crowd stakes on one
  proposal in one block without conflict. In the tests, 64 supporters do.
- **A block cannot change its own conviction.** A stake made at a timepoint
  contributes nothing at that timepoint, and every transaction in a block shares
  one. So no stake or withdrawal in a block changes the conviction an execution
  in that block reads. Support cannot be flashed in and out, and a stake and an
  execution in one block both land, in either order.
- **The cap goes to one stake.** A proposal's room for stake is a
  `CapacityConstraint` that stakes consume. In a block, the runtime admits no
  more of them than it held at the block's start, so no proposal ever holds more
  than the sums can carry.
- **One payout a block.** An execution reads the treasury as the block started.
  Two in one block would each be judged as if the other had not paid, so each
  takes an exclusive lock on one cell.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/growth.rs`](src/growth.rs) | The clock that doubles every half-life, and conviction from the two sums. |
| [`src/threshold.rs`](src/threshold.rs) | The conviction a proposal needs, in 256-bit arithmetic. |
| [`src/implementation.rs`](src/implementation.rs) | The treasury: proposing, staking, withdrawing, executing, cancelling and releasing. |
| [`tests/growth.rs`](tests/growth.rs) | The clock and the sums, against the formula they stand for. |
| [`tests/threshold.rs`](tests/threshold.rs) | The threshold, against its formula. |
| [`tests/test.rs`](tests/test.rs) | The treasury, including the same-block cases. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | The RV32 artifact, at the most a proposal holds. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p conviction --locked
```

Expected: **28 tests pass**, and 1 RV32 test is ignored.

[`tests/growth.rs`](tests/growth.rs) (5) checks the clock: it doubles exactly
every half-life, reads two to the power within a part in 2^40 everywhere else,
and never runs backward. On 200 random histories of stakes and withdrawals, the
two sums give the conviction of every stake summed, and neither goes below
zero. The largest stake fits.

[`tests/threshold.rs`](tests/threshold.rs) (3) checks the threshold against its
formula: on 5,000 small random treasuries, it is exactly the least whole
conviction at or above it, and on 2,000 of every size, asking for more, or from
less, never needs less.

[`tests/test.rs`](tests/test.rs) (20) runs the treasury with two ERC20s. A
proposal passes on the second its conviction reaches its threshold, and not a
second before. A withdrawal lets conviction fade. A late whale waits a
half-life. A stake and an execution in one block both land, in either order.
A request for the most one may never passes. 64 supporters stake in one block,
and build what one staking as much would. Stakes and withdrawals in one block
add up alike in either order. A block pays one proposal, whether two
transactions or one ask, and a proposal is paid once. An execution and a
cancellation conflict. The last of a proposal's room goes to one stake, and two
withdrawals of more than was staked leave one. A stake left on a closed
proposal counts until anyone releases it, and is released once. Expired and
cancelled proposals take no stakes and pay nothing. Proposal numbers, the fee
and the terms are checked.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p conviction
thruput test -p conviction
```

It runs a proposal with the most a proposal holds staked on it, by 32
supporters, a half-life apart. It is paid, and every stake comes home. It prints
the gas of each call, and checks that none grows with the number of supporters:
the last stake costs what the second did. Where in a half-life a stake falls
changes its cost a little, since the clock multiplies once for each bit set in
that fraction.

## How it works

**Conviction.** An amount `x` staked at `s` contributes, at a later `t`,

```text
x · (1 − 2^(−(t − s)/h))
```

where `h` is the half-life. A withdrawal contributes the same with `−x`, so
the conviction it built fades by half every half-life. A proposal's conviction
is the sum over its stakes and withdrawals. With 1,024 staked from the start,
it is 512 after one half-life, 768 after two, and if the stake is withdrawn
then, 384 after three.

**The two sums.** Write the clock `g(t) = 2^((t − c)/h)`, from the proposal's
creation `c`. Then the term is `x · (g(t) − g(s)) / g(t)`, and

```text
conviction · g(t) = Σ x·(G − g(s)) − Σ x · (G − g(t))
```

where `G` is the clock after 32 half-lives, the longest a proposal lives. The
contract keeps `Σ x`, the stake, and `Σ x·(G − g(s))`, what the stakes earn by
the end. A stake adds to both and a withdrawal subtracts from both, so neither
depends on order, and both merge. The second sum counts down from `G` rather
than up from zero because a withdrawal subtracts more than its stake added.
`Σ x·g(s)` would go negative, which a `Balance` cannot, but the earnings to the
end never do.

**The clock.** [`clock`](src/growth.rs) computes `2^16 · 2^((t − c)/h)` in
integers: two to the whole half-lives is a shift, and the fraction of a
half-life takes one multiplication for each of its 48 bits that is set, by a
root of two rounded down. It never runs backward, which is what keeps a
withdrawal from taking out more than its stake put in. A proposal lives at most
32 half-lives, so the clock is at most 2^48, and the most a proposal holds,
`MAX_STAKE` = 2^78, keeps the sums below 2^126.

**The threshold.** A proposal asking for `r` of a treasury holding `R` needs

```text
m · S · (β / (β − r/R))²
```

where `β` is the most share of the treasury one proposal may ask for, `m` the
share of the effective supply a small one needs, and `S` the **effective
supply**: all the stake held, or `min_effective_supply`, whichever is more.
With `β` a half and `m` an eighth, a request for a quarter of the treasury needs
half the effective supply. This is 1Hive's threshold, with its weight `ρ`
written as `m · β²` and conviction measured in stake, so that it approaches the
stake rather than `stake / (1 − α)`.

**Proposing.** Anyone proposes paying an amount of the **funds token** to a
beneficiary, as their own proposal, numbered as they choose. They post the
SHA-256 of its text and pay the treasury a fee. A proposal stays open for the
terms' `lifetime`.

**Staking and withdrawing.** Supporters stake the **stake token** on open
proposals, and withdraw it at any time.

**Executing.** Anyone executes a proposal whose conviction has reached its
threshold, and it is paid. `standing(proposal)` shows the stake, conviction and
threshold.

**Closing.** A proposer may cancel their proposal while it is open. Once a
proposal is executed, cancelled or expired, its stakes still count in the
effective supply until they leave, so anyone may `release` a stake to its
supporter.

## Incentives, abuse and limits

| Concern | Design | Test |
| --- | --- | --- |
| Borrowed tokens, or a whale in the last block | Conviction is stake times time. A stake counts nothing in its own block, and half after a half-life | `a_late_whale_waits_like_everyone_else` |
| Staking and executing in one block | No stake or withdrawal in a block changes the conviction at its timepoint, or the effective supply an execution reads | `a_stake_and_an_execution_in_one_block_both_land` |
| Draining the treasury with one request | The threshold rises without bound as a request nears `β · R`, and one for that or more never passes | `asking_for_too_much_never_passes` |
| Two executions in one block, judged on the same funds | An exclusive lock: a block pays one proposal, and the next is judged on what is left | `a_block_pays_one_proposal`, `a_proposal_is_paid_once` |
| Two executions in one transaction | The lock holds only against other transactions, so `execute` also refuses a block that has paid | `one_transaction_pays_one_proposal` |
| An execution and a cancellation in one block | They write different statuses, which conflict | `an_execution_and_a_cancellation_conflict` |
| A proposal or a release sent twice in a block | An exclusive lock on the proposal; the stake is a `Balance` that releases subtract from | `proposers_number_their_own_proposals`, `a_stake_is_released_once` |
| Withdrawing more than was staked | Each supporter's stake is a `Balance`, checked against the block's start | `withdrawals_take_out_what_was_put_in` |
| Overflowing the sums | A proposal holds at most `MAX_STAKE`, in a `CapacityConstraint` the runtime keeps | `the_room_on_a_proposal_goes_to_one_stake`, `the_largest_stake_fits` |
| A few supporters passing proposals while nobody else stakes | The effective supply never counts less than `min_effective_supply` | `an_expired_proposal_returns_its_stakes` |
| Stake left on closed proposals, raising every threshold | Anyone may release it to its supporter | `a_stake_left_on_a_closed_proposal_counts_until_released` |
| Proposal spam | Each proposal pays the treasury a fee. No call reads more than one proposal | `a_proposal_pays_its_fee` |
| Unbounded work | No call loops over proposals or supporters; the clock is at most 48 multiplications | `guest_a_proposal_with_the_most_staked` |
| Proposals that never close | A proposal expires after its lifetime, at most 32 half-lives, and its stakes go home | `an_expired_proposal_returns_its_stakes` |

What it does not protect against:

- **A patient majority.** Conviction slows a majority down; it does not stop
  one. Stake enough for long enough and a proposal passes. One payout can take
  at most `β` of the treasury, but a majority can pass several in a row.
- **Stake is power.** One token is one unit of stake, however many members
  hold it. If one holder has most of the stake token, they decide.
- **The proposal's text.** The contract keeps its SHA-256. Publishing the text,
  and checking that the beneficiary does what it says, is up to the community.
- **A small effective supply.** If `min_effective_supply` is set low, a few
  supporters can pass small proposals while nobody else stakes. Set it to a
  share of the stake token's supply.
- **A free proposal.** With no fee, anyone can open proposals at the cost of
  their storage. The fee goes to the treasury.
- **Rounding.** The clock reads to a part in 65,536 of its starting value, so
  conviction can be off by that share of what moved. Thresholds round up.
- **The tokens.** Both are trusted to behave as ERC20s. The stake and funds
  tokens must differ, so that stakes are never paid out.

## Try a change

In `execute`, in [`src/implementation.rs`](src/implementation.rs), change
`self.last_payout.set_exclusive` to `self.last_payout.set`, and rerun
`a_block_pays_one_proposal`. Both executions now commit: each wrote the same
block height, and equal writes merge. The second proposal was judged on the
treasury before the first was paid, and passed on a threshold of 695, where it
needs 1,000 once the treasury is smaller. Its stake of 1,000 never reaches
that.

Next: [Waitlist](../waitlist/README.md) for a fee that concurrent callers
share, or [Voting](../voting/README.md) for polls with rounds.
