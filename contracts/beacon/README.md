# Beacon: randomness nobody can bias

A contract that needs a random number has nowhere good to get one. A block's
producer chooses what goes in it, so anything taken from the block is theirs to
steer. Asking many people to commit to secrets and then reveal them is better,
but the last to reveal sees everyone else's secrets first. They can work out
the result with and without their own, and keep quiet if that suits them.

This project closes that gap with a **verifiable delay function** (VDF). A
round's seed comes from its contributors' secrets, and its randomness is the
seed squared 2^T times modulo RSA-2048. Each squaring needs the one before, so
having many computers does not help. Whoever withholds a reveal cannot learn in
time what difference it made. Anyone who has done the squarings finalizes the
round, with a proof that the contract checks in two 128-bit exponentiations,
whatever T is. That check is 2048-bit arithmetic, written in plain Rust in the
contract. It costs about 42 million gas.

Then [Sortition](sortition/src/implementation.rs) uses the beacon. An organizer
enrolls candidates, and a beacon round decides which of them take a draw's
seats, as Athens filled its offices by lot. It uses the shuffle Ethereum uses to
pick its committees.

Read [Counter](../counter/README.md) first, and
[Commitments](../commitments/README.md) for another example of cryptography
checked in a contract.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without a
node or npm:

```sh
cargo test -p beacon -p sortition --locked
```

Expected: **36 tests pass**, and two RV32 tests are ignored.

- **The VDF** (8): outputs and proofs match an independent implementation in
  Python's big integers, and wrong ones fail.
- **The beacon** (14): a round runs from commitments to randomness. Each phase
  takes only its own calls, and a commitment counts only in its own round.
  Forty contributors commit in one block and reveal in another. Two provers
  finalize one round in one block, and both land. A round nobody revealed in is
  void. Every caller pays for what they store.
- **Sortition** (12): the shuffle matches Ethereum's, and seats exactly as many
  as the draw has. Enrollment closes before the seed can be known, and a draw
  on a void round moves to a later one.
- **Generated checks** (2): in each crate, the storage roots do not collide.

The expected exceptions can appear in the output; the final result is what
determines success.

To run the compiled contracts in the RV32 guest, and see what they cost:

```sh
thruput build -p beacon
thruput build -p sortition
thruput test -p beacon -- --nocapture
thruput test -p sortition -- --nocapture
```

Here is one run with SDK 0.64.0 and CLI 0.48.1:

| Call | Gas |
| --- | ---: |
| `commit` | 42,500 |
| `reveal` | 125,000 |
| `finalize`, over eight rounds | 40.5M to 43.0M |
| Sortition `create` | 124,000 |
| Sortition `enroll`, 32 candidates | 1.42M |
| Sortition `seat`, one lookup | 232,000 |

`FINALIZE_GAS` (90M) is about twice the costliest. The cost varies a little,
with how far the proof's prime is from where its hash lands, and a prover can
measure its own finalization before sending it. The beacon's stack stays under
19 KiB.

To be a prover off the chain, evaluate a sealed round's seed:

```sh
cargo run -p beacon --release --example evaluate -- <seed, 64 hex digits> <squarings>
```

On the machine that ran these tests, 2^20 squarings and the proof took 15
seconds with this crate's portable arithmetic. A tuned big-number library is
several times faster.

## Read in this order

| File | What it does |
| --- | --- |
| [`beacon/src/mont.rs`](beacon/src/mont.rs) | Montgomery multiplication on 32-bit limbs: modular arithmetic with no division. It works at two sizes, 2048 bits for RSA and 128 for the proof's prime. |
| [`beacon/src/vdf.rs`](beacon/src/vdf.rs) | Wesolowski's VDF modulo RSA-2048: hashing a seed to a challenge, hashing to a prime, checking a proof, and computing one. |
| [`beacon/src/implementation.rs`](beacon/src/implementation.rs) | The beacon: rounds on a schedule, commitments, reveals that add up, and finalization. |
| [`sortition/src/shuffle.rs`](sortition/src/shuffle.rs) | The swap-or-not shuffle, as Ethereum's `compute_shuffled_index`, and its inverse. |
| [`sortition/src/implementation.rs`](sortition/src/implementation.rs) | Draws: an organizer enrolls candidates, and a beacon round seats some of them. |
| The tests | `beacon/tests/vdf.rs`, `beacon/tests/test.rs` and `sortition/tests/test.rs` run natively. `tests/test_rv32.rs` in each crate measures the RV32 build. |

## A round

Round `r` opens at `origin + r·period`. It runs in three phases:

1. **Commit**, until `commit_span` after it opens. A contributor sends a hash of
   their address, the round and a 32-byte secret. The contract stores it under
   that round. Committing to a later round early is allowed.
2. **Reveal**, for `reveal_span`. The contributor sends the secret. The contract
   checks it against their commitment in that round, deletes the commitment,
   and adds the secret, as four 64-bit numbers, to the round's four sums.
3. **Sealed.** The seed is a hash of the beacon, the round, the count of reveals
   and the sums. Anyone computes `x` from it, then `y = x^(2^T)` and the proof,
   and calls `finalize`. The contract checks the proof and stores the round's
   randomness, a hash of `y`.

Contracts read `randomness(round)`. A contract that wants randomness unknown at
some time picks a round whose reveals begin then or later:
`first_round_revealing_after(time)`.

### How the proof works

Write `2^T = q·ℓ + r` for a 128-bit prime `ℓ`. The proof is `π = x^q`, and
then `y = π^ℓ · x^r`. The verifier needs only `ℓ` and `r = 2^T mod ℓ`, so its
work does not grow with `T`. `ℓ` is hashed from `x` and `y`, so a prover cannot
pick one that suits a false `y`. They would need an `ℓ`-th root modulo
RSA-2048, and nobody knows how to take one without its factors. `y` and `-y`
are treated as one value. `-1` is the one element whose order everyone knows,
so a proof for `y` is also a proof for `-y`.

## Why it is a Thruput example

- **Reveals add, and additions merge.** The round's sums are `Balance`s, and a
  reveal uses `lazy_increase` on each. Any number of reveals land in one block,
  and so do any number of commitments, since each is its own item. The test
  puts forty of each in one block.
- **Same bytes, no conflict.** A round's output is a function of the round, so
  every finalization writes the same 32 bytes. Two writes of the same value do
  not conflict, so two provers who finalize in one block both land, even if one
  sends `-y` and the other `y`.
- **Big-number cryptography in a contract.** Verifying the proof is two
  2048-bit exponentiations, done together: about 230 Montgomery products, each
  8,192 word-by-word multiplications. It needs no special host call. It is
  under 400 lines of plain Rust, and it runs the same natively and in the
  guest.

## Sortition

An organizer creates a draw with a number of seats, bound to a beacon round
whose reveals have not begun, and enrolls candidates in order. Enrollment closes
when that round's reveals begin, before anyone can know the seed. Once the
round is final, the round's randomness and the draw's id key a shuffle of the
candidates, and the first `seats` positions are seated.

- `seated(draw, candidate)` shuffles one candidate's index to find its position.
- `seat(draw, s)` runs the shuffle backwards to find the candidate in position
  `s`.

Each is 180 hashes, whatever the size of the pool, and nothing scans the
candidates. Every draw takes its randomness from the beacon fixed in the
contract's terms. An organizer cannot name a "beacon" of their own that
answers whatever they like.

If nobody reveals in a draw's round, it has no randomness. Anyone may then move
the draw to the first round whose reveals have not begun. Only a void round
moves. A round with reveals already has a result that anyone who does the
squarings can know. If it could move, they could redraw a result they did not
like.

## Incentives, DoS and limits

| Concern | Design | Test |
| --- | --- | --- |
| The last revealer chooses | A choice to reveal or not changes the seed, but the delay keeps its effect unknown until the reveal phase has ended | See the assumptions below |
| A round with a known seed | A round nobody revealed in is `Void` and has no output. Its seed was fixed from the start, so its output could have been computed in advance | `a_round_nobody_revealed_in_is_void` |
| A false output | The proof is checked; `y` and `π` must be residues below N | `a_wrong_evaluation_is_refused`, `wrong_claims_fail` |
| Revealing someone else's secret | A commitment names its contributor | `only_the_contributor_reveals_their_commitment_once` |
| Committing after the deadline | A commitment is stored under the round it was sent for, and a reveal looks only there. One sent late under a later round, still taking commitments, does not count in an earlier one | `a_commitment_counts_only_in_the_round_it_was_made_for` |
| Counting a secret twice | A reveal deletes its commitment with an exclusive lock, so of two in one block one lands | `a_commitment_revealed_twice_in_one_block_counts_once` |
| Heavy calls | The caller pays for their own transaction. A proof is checked in about 42M gas, whatever its delay. The prime search stops after 4,096 odd numbers | RV32 tests |
| Storage griefing | Each call pays a native-token item fee for what it stores: a commitment; a round's five sums on its first reveals (several first reveals in one block each pay); an output. Sortition charges the organizer for the draw and two items a candidate | `callers_pay_for_what_they_store`, `the_organizer_pays_for_the_draw` |
| A rigged pool | Enrollment closes when the round's reveals begin, and only the organizer enrolls | `enrollment_closes_before_the_seed_can_be_known`, `only_the_organizer_enrolls_and_each_candidate_once` |
| Redrawing a result | Only a void round moves | `a_draw_on_a_void_round_moves_on` |
| Two enrollments racing | Both would number from the same count. Their writes are exclusive, so one lands and the other retries | `two_enrollments_in_one_block_conflict` |

### What it assumes

- **At least one honest contributor reveals.** If everyone who reveals is one
  party, they knew the seed all along. They could square it during the commit
  phase, then reveal or void the round as suits them. A draw's candidates, or
  anyone with a stake in a round, should contribute to it. One honest secret is
  enough.
- **Nobody squares `delay` times within `reveal_span`.** The schedule sets this.
  Choose the delay for the fastest evaluator anyone might have. Hardware built
  for this can be much faster than a laptop. The beacon's latency is then how
  long an honest prover takes, which can be far longer.
- **Nobody has factored RSA-2048.** RSA Laboratories published it in 2001 for
  its Factoring Challenge, and says no record of its factors was kept. Anyone
  with them could skip the squarings. So could a quantum computer large enough
  to factor it.
- **The organizer chooses the pool.** Sortition makes the draw fair to the
  candidates enrolled, not the enrollment fair. An organizer could also create
  several draws on one round and show only the one they like. Announce a draw's
  id before its round reveals.
- **A void round delays a draw.** Every move goes to a later round, so a draw
  whose rounds keep going void never finishes.

## Try a change

1. In [`beacon/src/implementation.rs`](beacon/src/implementation.rs), `reveal`
   deletes the commitment with `delete_exclusive`. Change it to `delete`, and
   run `cargo test -p beacon --test test`.
   `a_commitment_revealed_twice_in_one_block_counts_once` fails. Both reveals
   now land in one block, and Alice's secret is added twice. Which other
   contributor could she harm that way, and which could she not?
2. In [`sortition/src/implementation.rs`](sortition/src/implementation.rs),
   `move_on` checks `beacon.entropy(draw.round).reveals == 0`. Remove that
   check, and run `cargo test -p sortition --test test`.
   `a_draw_on_a_void_round_moves_on` fails, because a round with reveals can
   now move. Who could use that, and how?
