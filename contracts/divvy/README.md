# Divvy: split a pot of tokens so that nobody envies anybody

A DAO winds down, a guild splits its loot, a team splits a prize paid in
several tokens. The usual way on chain is pro-rata: each member takes their
share of every token. But people want different things. One member wants to
cash out in the stablecoin, another believes in the governance token, a third
collects the art. Pro-rata gives each of them a slice of everything, and most
of it goes to someone who would rather have something else.

A divvy splits the pot with a market. Each member gets a budget, in a money
that is good for nothing else, in proportion to their shares, and reports what
each token is worth to them. The contract finds the prices at which, when each
member spends their whole budget on what gives them the most for the price,
every token is sold exactly. This is the competitive equilibrium from equal
incomes (Varian, 1974), the textbook fair split:

- **Nobody envies anybody.** Every member could have afforded every other
  member's part, and chose their own. With unequal shares, nobody envies
  another's part scaled to their own budget.
- **Nobody does worse than pro-rata.** A member with a quarter of the shares
  gets at least a quarter of what the whole pot is worth to them, which is
  exactly what pro-rata gives.
- **Nothing is wasted.** No other split gives somebody more without giving
  somebody less.

The contract finds the equilibrium by *proportional response* (Wu and Zhang,
2007; Zhang, 2011): each round, each member splits their budget across the
tokens in proportion to what each token gave them the round before. A token's
price is what is bid on it, and each bidder gets the part of it that their bid
is of the price. The rounds converge to the equilibrium.

What makes it a Thruput example:

- **The market clears on chain, in one transaction.** Settling a divvy of 32
  members and 8 tokens runs 1,000 rounds and updates 256 bids a round, each
  with two of the runtime's 128-bit multiply-divides: 155 million gas. Nobody
  has to trust an off-chain solver, and the contract measures its own result:
  it records the worst envy and the worst share it left.
- **A crowd reports and claims at once.** A member's commitment, report and
  account are their own, so all 32 commit in one block, reveal in one block,
  and claim in one block. A claim writes only its member's account. It reads
  every member's account, and the divvy's balance of each token, as its block
  began, and takes from that balance, which every claim in the block can.
- **The split keeps working.** A member's part of a token is a fraction of
  everything the divvy ever receives of it, so tokens that arrive after it
  settles are split the same way, and members claim again. A member's totals
  have 256 bits, so no amount of a token that passes through outgrows them.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p divvy --locked
```

Expected: **24 tests pass**, and 3 RV32 tests are ignored.

[`tests/market.rs`](tests/market.rs) (8) runs the market alone. Two members who
want different tokens each get theirs. Members who agree split pro-rata. A
token nobody values has no price. Only the ratios of a report matter. The
widest numbers fit. On 30 random markets of up to 32 members and 8 tokens, each
member gets what an independent floating-point equilibrium gives them, to a
part in a thousand of everything. Most of those markets end with no envy at
all, and none with more than 0.1%.

[`tests/test.rs`](tests/test.rs) (16) runs the contract: the DAO below, a
member who reveals nothing, a divvy with no reports, a token nobody values,
tokens that arrive later, more of a token passing through than it can hold,
sealed reports, 32 members reporting and claiming in one block, conflicts that
keep a claim or a settlement from landing twice, tokens that refuse a transfer
or fail outright, the terms, and storage paid for by the founder.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p divvy
thruput test -p divvy
```

They measure, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| Commit to a report | 51k |
| Reveal a report of 8 values | 132k |
| Settle 32 members and 8 tokens, every value set: 1,000 rounds | 155M |
| Settle 32 members who agree: 2 rounds | 3.5M |
| Claim 8 tokens, reading 32 accounts | 1.95M |

`SETTLE_GAS` is 300 million, and the RV32 tests check that the costliest
settlement stays under two thirds of it. The costliest has every value set, so
that no bid is zero, and runs every round. How large the values are does not
matter, since a 128-bit division has a flat price. The stack
peaks at 11.5 KiB. The guest splits the pot to the unit as the native build
does. The contract is compiled for size (`opt-level = "s"` in the workspace
`Cargo.toml`): its code is 41 KiB, where at the default level it is 54 KiB.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/market.rs`](src/market.rs) | The market: proportional response in integers, and the measures of envy and share. Pure, and usable off chain. |
| [`src/implementation.rs`](src/implementation.rs) | The divvy: sealed reports, settling, and claims. |
| [`tests/test.rs`](tests/test.rs) | The DAO, and the crowds in one block. |

## A DAO winds down

The test `a_dao_winds_down` splits a treasury of three tokens among four
members with a share each. Each reports what the whole pot of each token is
worth to them:

| Member | Stablecoin | Governance | Art | Gets | Worth to them, pro-rata | Worth to them, divvy |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| Alice, cashing out | 100 | 10 | 0 | ¾ of the stablecoin | 25% | 68% |
| Bob, a believer | 20 | 100 | 5 | ¾ of the governance token | 25% | 60% |
| Carol, a collector | 10 | 10 | 100 | ¾ of the art | 25% | 62% |
| Dave, who does not mind | 50 | 50 | 50 | ¼ of each | 25% | 25% |

The worth is of everything in the pot, by the member's own report. Dave values
the three alike, so he sets the prices: each token costs a third of the budget,
and Dave's share buys a quarter of each. Alice, Bob and Carol each get more than
twice what pro-rata gives them. Dave gets exactly his quarter. He would be no
better off with anybody else's part, and neither would anybody else.

## How a divvy runs

1. **Start.** The founder deploys the divvy and starts it in one transaction,
   with its terms: the members and their shares, the tokens, and two
   deadlines. Anyone adds to the pot with a plain transfer, at any time.
2. **Commit.** Before reports close, each member commits to their report: see
   `commitment`. A member may commit again, and the last commitment stands.
3. **Reveal.** Until reveals close, each member reveals the report they
   committed to, with its salt. A report has a value for each token, not all
   zero. Only the ratios matter.
4. **Settle.** Then anyone settles, once. Each member who revealed is a buyer,
   with their shares as their budget. A member who did not reveal gets their
   pro-rata part of every token, and so does everybody of a token no buyer
   values. The buyers split the rest of each token by the market. Settling
   writes each member's fraction of each token, and records the worst envy and
   the worst share.
5. **Claim.** Each member claims their fraction of everything the divvy has
   received of each token, less what they have been paid. They may claim as
   often as they like.

### The market in integers

Each member's budget is their shares times 2⁶⁴, and their bids always sum to it
exactly: each part of a split rounds down, and what that leaves goes to the
token that gave them the most. A fraction of a token is in parts of 10¹⁸. The
runtime's 128-bit multiply-divide keeps every product exact, on a 256-bit
intermediate. The market stops early when a round changes no bid: reports that
agree, or a member alone on each token, settle in a few rounds.

After a finite number of rounds the market is near the equilibrium, not at it.
It is slowest where a member is nearly indifferent between two tokens, so the
outcome records how far from fair it ended:

- `worst_envy_ppm`: how much more any buyer values another's part, scaled to
  their own budget, than their own, in parts per million. Zero at the
  equilibrium.
- `worst_share_ppm`: the smallest part any buyer gets of what pro-rata would
  give them, by their own report, in parts per million. A million is exactly
  pro-rata.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Reporting after seeing the others | Reports are sealed until reports close: a member commits to a hash, and reveals after. The commitment names the member and has a salt, so nobody can copy it or guess the report. | `a_reveal_must_match_its_commitment` |
| A member who stalls | Settling needs no member. Anyone settles once reveals close, and a member who reveals nothing is split pro-rata. | `a_member_who_reveals_nothing_is_split_pro_rata`, `without_reports_everybody_is_split_pro_rata` |
| Claiming twice | A claim writes the member's account with `set_exclusive`. Two claims by one member in one block read the same account, and of the two, one lands. Claims by different members write different accounts, and all land. | `two_claims_by_one_member_in_one_block_conflict`, `every_member_claims_in_one_block` |
| Settling twice | The outcome is written with `set_exclusive`, and settling refuses once it is there. | `the_divvy_settles_once_after_reveals_close` |
| Paying out more than the pot | A member's fractions of a token sum, with everybody's, to at most one, and every payout rounds down. A claim pays at most what the divvy holds. | `every_member_claims_in_one_block`, `it_finds_the_equilibrium_of_random_markets` |
| Totals that overflow | What a divvy has received of a token is what it holds and what every member has been paid. Members' totals have 256 bits, and no shared counter keeps them, so tokens that pass through again and again are still split. | `tokens_pass_through_without_limit` |
| A broken token | A token that fails to say what the divvy holds owes nothing now, and a transfer it refuses is skipped and owed later. Neither holds up the other tokens. | `a_broken_token_holds_up_no_other` |
| Heavy settling | At most 32 members, 8 tokens and 1,000 rounds, so settling's gas is bounded, and the RV32 tests measure the costliest. Whoever settles pays for it, once for everybody. | RV32 tests |
| Storage | Members are fixed, so everything a divvy stores is bounded: its terms and outcome, and a commitment, a report and an account for each member. The founder sends the divvy `storage_needed` in native tokens when it starts, and nobody else pays. Committing again, and claiming again, store nothing new. | `the_founder_pays_for_everything_the_divvy_stores`, `the_largest_items_fit_their_sizes` |

What it does not protect against:

- The market is not strategy-proof. A member who knew everyone else's report
  could sometimes gain by misreporting, though in a market like this one by at
  most a factor of two (Chen, Deng, Zhang and Zhang, 2012), and sealed reports
  keep them from knowing. In a large divvy the gain vanishes.
- A member sees the others' reveals before revealing their own. They cannot
  change their report, but they can choose not to reveal, and take pro-rata
  instead.
- Values are for each token's whole pot, and the pot may grow before the
  divvy settles. Growth is split in the same fractions.
- The market is approximate: see `worst_envy_ppm` and `worst_share_ppm`.
- Each payout rounds down. What rounding leaves, less than a unit a member,
  stays in the divvy, and later claims pick it up as the totals grow.
- The founder picks the members, their shares and the tokens, and everyone
  sees them before committing anything. The tokens are trusted not to burn a
  claim's gas.

## Try a change

1. In `claim`, write the account with `set` instead of `set_exclusive`. Run
   `cargo test -p divvy --test test two_claims`. Alice's two claims in one
   block write the same account, and identical writes do not conflict: both
   land, and the second pays her again, out of Bob's part.
2. In `src/market.rs`, lower `ROUNDS` to 100. Run
   `cargo test -p divvy --test market`. The random markets now end more than a
   part in a thousand from the equilibrium, and a member who is indifferent
   between two tokens still holds 0.5% of the one they should not have.
