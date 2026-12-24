# Kleroterion: an escrow whose disputes go to a jury drawn in secret

Athens chose its jurors by lot, on the morning of each trial, with a stone
machine called a kleroterion. Nobody knew who would judge a case until the
court sat, so nobody could bribe or threaten a juror ahead of time.

A chain can draw a jury with a random number too, but the number is public:
the moment it is drawn, everyone knows who the jurors are, and has until they
vote to reach them. Here, each juror learns in private whether a round drew
them. Nobody else can tell, and the jury is known only as its members vote.

The court is an escrow. A buyer puts a deal's price in it, and either releases
it to the seller or gets it back from the seller. Either may dispute the deal
instead. Jurors bond for seats in a pool and register a Ristretto255 key. Each
round of a dispute has a base point hashed from a seed. A juror's draw is a
verifiable random function (VRF) of their key at that base. Computing it takes
the key's secret, and a juror who was drawn proves it when they vote. Jurors
commit to their votes and reveal them a phase later. The majority decides, and
the loser's fee pays the jurors who voted for the winner.

What makes it a Thruput example:

- **A VRF checked through a host call.** A proof is two multi-scalar
  multiplications on Ristretto255, which the runtime's `ristretto255_msm` host
  call does. Checking one, and casting the ballot, costs 0.40 million gas in
  the RV32 guest. The contract has no curve arithmetic of its own.
- **A jury that votes in one block.** Each ballot is its own item, and the
  round's counts are mergeable integers that each vote and reveal adds one to.
  So a whole jury votes in one block, and reveals in one block. Joining the
  pool adds a seat to a mergeable count too: a hundred jurors join in one
  block.
- **Callers pay for what they store.** Each call pays an item fee, in native
  tokens, for each item it adds, as in [Canary](../canary/README.md).

Read [Counter](../counter/README.md), [Airdrop](../airdrop/README.md) and
[Canary](../canary/README.md) first. Canary hashes a Ristretto255 point the
same way.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/vrf.rs`](src/vrf.rs) | The VRF: checking a proof, the output, hashing a base point, and the threshold a round draws at. |
| [`src/implementation.rs`](src/implementation.rs) | The court: deals, the pool, disputes, rounds, ballots, verdicts. |
| [`tests/common/mod.rs`](tests/common/mod.rs) | A juror's side: the prover, on curve25519-dalek, written apart from the contract. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p kleroterion --locked
```

Expected: **30 tests pass**, and 2 RV32 tests are ignored.

[`tests/vrf.rs`](tests/vrf.rs) (8) checks the cryptography. A proof from the
independent prover checks on the host and gives the juror's own output. It does
not check when sent by another account, under another key or base, with
another key's `Γ`, with a bit flipped, or with a response past the group's
order. A proof on the standard generator shows the key's secret. A threshold
draws the panel on average: 2,000 jurors at a panel of 100 draw within five
standard deviations of 100.

[`tests/test.rs`](tests/test.rs) (22) runs the court. A deal is released or
refunded, and a release and a dispute in one block conflict. A secret jury
decides a dispute: the drawn vote in one block and reveal in one block, the
winner takes the escrow, and the majority collect the loser's fee. Only the
drawn can vote, with their own proof, once. A juror who joins after the answer
is refused, even with a key ground to be drawn. A party cannot judge its own
deal. Votes are revealed only after voting closes, and a copied ballot cannot be
opened. A round short of its quorum, or tied, is drawn again, and after the
last round the escrow is split. A party that does not answer, or does not
reveal its share of the seed, loses. Settling, voting, revealing and collecting
each happen once, even twice in one block. Jurors leave and withdraw. Callers
pay for what they store.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p kleroterion
thruput test -p kleroterion
```

They run a dispute in the RV32 guest, with proofs from the off-chain prover:

| Call | Gas |
| --- | ---: |
| Join, checking the proof of the key's secret | 285k |
| Open a deal | 169k |
| Dispute it | 172k |
| Answer | 247k |
| Reveal a share of the seed | 166k |
| Draw the first round | 251k, and 43k a try |
| Draw a later round | 405k, and 43k a try |
| Vote, checking the VRF proof | 403k |
| Reveal a vote | 210k |
| Settle by a jury | 408k |
| Settle a split, after three rounds | 642k |
| Collect a share | 168k |

Hashing a round's base point tries strings until one is a point. About one in
four is, so most draws take a few tries and cost under a million gas. A draw
that takes all 256 would cost 11.5 million: `DRAW_GAS` covers it. No call's
stack goes past 13 KiB of the guest's default 30. The contract is compiled for
size (`opt-level = "s"` in the workspace `Cargo.toml`): its code is 53 KiB,
where at the default level it is 79 KiB, past the chain's 64 KiB cap.

## A dispute

Every step has a phase, an hour in the tests, to happen in.

| Step | Who | When | What it does |
| --- | --- | --- | --- |
| `open` | The buyer | | Puts the price in escrow. |
| `release` or `refund` | The buyer, or the seller | While open | Pays the seller, or the buyer. |
| `open_dispute` | Either party | While open | Pays the fee, and commits to a share of the seed. |
| `answer` | The other party | Within a phase | Pays the fee, and commits to its share. This fixes the pool. |
| `reveal_seed` | Each party | Within a phase of the answer | Reveals its share. |
| `draw` | Anyone | Once both shares are in | Hashes the round's base point and sets its threshold. |
| `vote` | A drawn juror | Within a phase of the draw | Proves the draw, and casts a ballot that hides the vote. Puts a stake at risk. |
| `reveal` | Anyone with the salt | The phase after | Opens the ballot, counts the vote, and gives the stake back. |
| `settle` | Anyone | Once the dispute has come to something | Pays out. |
| `collect` | Anyone | Once settled | Pays a juror in the majority their share. |

A round decides if it has at least the quorum of revealed votes and they are
not tied. Otherwise `draw` draws another round, with a new base point and so a
new jury, up to three. A party that does not answer, or does not reveal its
share of the seed, loses without a jury.

## The draw

A juror's key is `Y = x·B`, for the standard generator `B` and a secret `x`. A
round's base point `H` is hashed from the seed and the round, so that nobody
knows its logarithm. The juror's output is `SHA-256(Γ)`, where `Γ = x·H`. The
round draws the juror if the output's first 8 bytes, as a number, are below the
round's threshold.

Anyone can see `Y` and `H`. Computing `x·H` from them is the computational
Diffie–Hellman problem, so only the juror knows their output. When they vote,
they send `Γ` with a proof that it has `Y`'s logarithm: a Chaum–Pedersen proof
`(c, s)`, made non-interactive by hashing, in the style of RFC 9381's ECVRF.
The contract recomputes the prover's commitments

```text
U = s·B + c·Y
V = s·H + c·Γ
```

and checks that `c` is the first 16 bytes of the SHA-256 of the owner's
address, `Y`, `H`, `Γ`, `U` and `V`. The owner is in the hash, so nobody can
send a juror's proof as their own. Since `x` fixes `Γ`, a juror has one output a
round and cannot pick another.

The threshold is `2⁶⁴ · panel / seats`, for the seats the pool had when the
dispute was answered. Each seat is drawn with probability `panel / seats`, so a
round draws the panel on average. The number drawn varies: with 40 seats and a
panel of 7, it is 4 or more in 94 rounds of 100. A round short of its
quorum is drawn again.

Joining asks for the same proof with `B` as the base, where `Γ` is the key
itself: a proof that the caller holds the key's secret, bound to their address.

## The seed

The seed is both parties' secrets. The disputer commits to a salt when it opens
the dispute, and the other party to its own when it answers. Each commitment
names its party, so neither can copy the other's. Once both are in, each
reveals its salt. The base point of round `r` is hashed from both salts and
`r`.

Neither party can choose the jury. Each picks its salt before seeing the
other's. The party that reveals second sees the seed first, but its only
choices then are to reveal or to lose.

It does see the seed before the draw, though, and could try keys until one is
drawn and join with it. So the pool is fixed when the dispute is answered,
before either salt is revealed: a juror must have joined in an earlier block,
and the threshold divides the seats there were then.
`the_pool_is_fixed_when_the_dispute_is_answered` is that attack.

## Paying the jury

| Outcome | Escrow | Fees | Stakes lost by jurors who did not reveal |
| --- | --- | --- | --- |
| A jury decides | To the winner | The winner's back to them. The loser's to the jurors who voted for the winner, in equal shares; what does not divide goes to the winner. | To the same jurors |
| Nobody answers | To the disputer | Back to the disputer | None |
| One party reveals its share, the other does not | To the one that did | Both to the one that did | None |
| Neither reveals its share | Split | Each back to its party | None |
| No round decides | Split, the buyer taking any odd unit | Each back to its party | Split with the escrow |

A juror's stake leaves their bond when they vote and comes back when they
reveal, whichever way they voted. A juror who votes and does not reveal loses it.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Leaning on a juror before the vote | Only the juror can tell whether a round drew them. Their ballot is the first anyone learns of it. | `only_the_drawn_can_vote` |
| Voting without being drawn | A ballot carries a VRF proof, which the contract checks, and the output must be below the threshold. | `only_the_drawn_can_vote`, `tests/vrf.rs` |
| A party choosing the jury | The seed is both parties' salts, each committed before either is revealed, and each commitment names its party. | `a_copied_commitment_cannot_be_opened` |
| Joining once the seed is known | The pool, and the threshold's count of seats, are fixed at the answer, before either salt is revealed. | `the_pool_is_fixed_when_the_dispute_is_answered` |
| A party judging its own deal | A juror whose owner is the buyer or the seller cannot vote in the deal's dispute. | `a_party_cannot_judge_its_own_deal` |
| Following the jury | Ballots hide their votes until voting closes. A ballot names its juror's key, so a copy of another's cannot be opened. | `a_vote_is_revealed_after_voting_closes` |
| Voting and then hiding the vote | The stake is lost to the jury that decides. | `a_round_short_of_its_quorum_is_drawn_again` |
| Stalling | Every step has a phase. A party that does not answer or reveal loses; a round short of its quorum is drawn again, up to three; after that the escrow is split. | `an_unanswered_dispute_goes_to_the_disputer`, `a_party_that_hides_its_share_loses`, `after_the_last_round_without_a_verdict_the_escrow_is_split` |
| Frivolous disputes | Each party pays a fee, and the loser's pays the jury. | `a_secret_jury_decides_a_dispute` |
| Paying out twice | The deal's stage, each ballot, and each juror are written with `set_exclusive`: of two calls in one block that would each pay, one lands. | `two_settlements_in_one_block_conflict`, `a_juror_acts_once_in_a_block`, `a_release_and_a_dispute_in_one_block_conflict` |
| Leaving to dodge a lost stake | A juror who leaves votes no more, and withdraws two phases later, once every reveal they could owe has closed. | `a_juror_leaves_and_withdraws_two_phases_later` |
| Heavy calls | A vote checks two host calls' worth of proof, which the voter pays for. A draw's tries are bounded at 256, which `DRAW_GAS` covers. | RV32 tests |
| Storage griefing | A non-refundable item fee in native tokens for each item stored. `item_fee_needed` sizes it for the largest item, a deal, and a test pins that size. The founder pays for the terms and the count of seats. | `callers_pay_for_what_they_store`, `the_largest_item_fits_the_fee` |

What it does not protect against:

- **Buying seats.** Seats cost bonds, not identities. Whoever holds a share of
  the seats is drawn in that share, and a party that holds most of them can
  decide its own disputes. A party can also join just before it disputes or
  answers. The bond is what this costs.
- **Bribes after the vote.** A juror's ballot shows they were drawn. A briber
  who promises to pay jurors who reveal a vote for one side can check who did.
  Secrecy protects the jury until it votes, not after.
- **Jurors who do not show up.** Nobody knows who was drawn, so nobody can make
  a drawn juror vote; the fee is what makes it worth their while. A round with
  too few is drawn again.
- **The Schelling point.** Jurors are paid for voting with the majority, so
  each votes for what they expect the others to vote for. That is the truth
  when the evidence is clear, and a coin toss when it is not.
- **Evidence.** The deal's agreement is a hash. Where the documents and the
  evidence live, and that jurors can read them, is up to the parties.
- **Two draws of one round in one block** write the same round, so both land,
  and both callers pay its item fee.
- The currency is trusted, as in any escrow.

## Try a change

1. In `vote`, check the juror joined before the round was drawn rather than
   before the dispute was answered: change `answer.answered_at` to
   `round.drawn_at` in the `JoinedLate` check. Run
   `cargo test -p kleroterion --test test pool`. The seller, who revealed last
   and knew the seed, ground a key the round draws and joined with it before
   revealing; now that juror's ballot counts.
2. In `reveal`, write the ballot with `set` instead of `set_exclusive`. Run
   `cargo test -p kleroterion --test test once_in_a_block`. Two reveals of one
   ballot in one block now write the same thing, so they do not conflict: both
   land, the vote counts twice, and the juror gets their stake back twice.
