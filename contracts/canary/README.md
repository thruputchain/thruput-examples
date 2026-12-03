# Canary: a ladder of curves, and accounts that move to post-quantum keys when one falls

Every Ed25519 key, and every secp256k1 and P-256 key, is safe only while nobody
can take a discrete logarithm on its curve. Nobody will announce the day they
can. A canary asks them to prove it, for a bounty.

The canary is a ladder of discrete-logarithm puzzles. Each rung is a point on
an elliptic curve whose logarithm nobody knows: from a 32-bit curve, which a
laptop breaks in a second, up to secp256k1 and P-256, and Ristretto255, the
group of Ed25519 keys, which every canary starts with. Whoever finds a rung's
logarithm takes the rung and its bounty, and the canary records the largest
curve that has fallen. A rung no classical computer can take is one only a
quantum computer will.

Anyone may open a rung on a curve of their choice. The contract checks that the
curve has no known shortcut, so its size is what a solver must beat, and then
hashes the puzzle point onto it, so the opener cannot know the answer either.
Anyone may add to a rung's bounty.

The canary is something other contracts read. The second crate is an account
with two keys: an Ed25519 key for every day, and an ML-DSA-65 key, which a
quantum computer cannot forge, to fall back on. The account asks the canary
whether a curve of its chosen size has fallen. Once one has, it stops taking
the Ed25519 key's word for anything, and anyone may remove that key from the
account's signers.

What makes it a Thruput example:

- **Post-quantum keys at the address level.** The chain itself checks ML-DSA-65
  signatures, and an account registers its own keys and their weights. So the
  account needs no signature code: it reads the weight its transaction's
  signers reached, and moving to post-quantum keys is one call that removes a
  registration.
- **A rung on Ed25519's own group.** The runtime's Ristretto255 host call checks
  a claimed Ed25519 private key's logarithm for 0.2 million gas.
- **Curves checked in one transaction.** Opening a rung on a 256-bit curve runs
  128 rounds of Miller–Rabin, a scalar multiplication and the MOV check, for 22
  million gas, paid by the opener.
- **Bounties a crowd adds to at once.** Funding adds to a rung's pot, and
  additions merge, so thirty funders land in one block. A claim writes its own
  rung's fall, so claims on different rungs land in one block too, unless two
  of them would each raise the record of the largest fall.

Read [Counter](../counter/README.md), [Airdrop](../airdrop/README.md) and
[Stellar account](../stellar-account/README.md) first.

## Read in this order

| Folder | Crate | What it does |
| --- | --- | --- |
| [`canary/src/curve.rs`](canary/src/curve.rs) | `canary` | Curves over prime fields: the checks, hashing a point onto a curve, and checking a logarithm. Pure, and usable off chain. |
| [`canary/src/ristretto.rs`](canary/src/ristretto.rs) | `canary` | The Ristretto255 rung, on the runtime's host call. |
| [`canary/src/implementation.rs`](canary/src/implementation.rs) | `canary` | The contract: rungs, bounties, commitments, claims, and the breach. |
| [`account/src/implementation.rs`](account/src/implementation.rs) | `canary-account` | The account that watches a canary. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p canary -p canary-account --locked
```

Expected: **40 tests pass**, and 3 RV32 tests are ignored.

[`canary/tests/curve.rs`](canary/tests/curve.rs) (16) checks the arithmetic.
The ladder's curves, secp256k1 and P-256 pass the checks. The contract's
Jacobian arithmetic finds the same logarithms as an affine reference written
apart from it, and accepts no others. Each kind of weak curve is refused with
its reason. 3,215,031,751 fools Miller–Rabin with each of the bases 2, 3, 5 and
7, and is still refused as a field: the bases are hashed from the curve.

[`canary/tests/test.rs`](canary/tests/test.rs) (17) runs the contract. A canary
starts with its Ristretto255 rung. Anyone opens a rung on a sound curve, and
none on a weak one. Thirty funders fund one rung in one block. The solver of a
32-bit rung, found in the test by baby steps and giant steps, takes the rung and
its bounty. Only the logarithm takes a rung. A claim needs a commitment from an
earlier block, and a copied claim takes nothing. Two claims on one rung in one
block conflict, and claims on different rungs share a block unless both raise
the breach. A bounty that lands in the block of the fall goes to the solver.
Callers pay for what they store, and the founder for the Ristretto255 rung's
pot.

[`account/tests/test.rs`](account/tests/test.rs) (7) runs the account against
the native executor's own signature verifier. Either key pays until the canary
sees a fall. After it, only the post-quantum key does, and once anyone retires
the Ed25519 key, the chain admits nothing that key alone signs.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p canary
thruput test -p canary
```

They run, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| Start a canary, hashing its Ristretto255 point | 126k |
| Open a 32-bit rung | 2.95M |
| Open a 64-bit rung | 5.67M |
| Open a 128-bit rung | 11.3M |
| Open a 256-bit rung, `a = 0` | 22.2M |
| Open secp256k1, the costliest | 22.3M |
| Open P-256 | 20.1M |
| Claim a 32-bit rung, and pay its bounty | 0.75M |
| Claim on secp256k1, with `n - 1` | 4.50M |
| Claim on P-256, with 2²⁵⁵ - 1, the costliest | 5.55M |
| Claim on Ristretto255 | 0.21M |

No call's stack goes past 18 KiB of the guest's default 30. The contract is
compiled for size (`opt-level = "s"` in the workspace `Cargo.toml`): its code
is 38 KiB, where at the default level it is within 2 KiB of the chain's 64 KiB
cap.

## A rung

A rung on a curve `y² = x³ + ax + b` modulo a prime `p`, with a generator `g` of
prime order `n`, asks for the logarithm of a point `P`: the `k` below `n` with
`k·g = P`. Its size is the bits of `n`. The best known classical attack,
Pollard's rho, takes about `2^(bits/2)` steps; Shor's algorithm, on a large
enough quantum computer, takes polynomially many.

The rungs the tests open:

| Curve | Bits | Rho steps, about | Who could take it |
| --- | ---: | ---: | --- |
| 32-bit | 32 | 2¹⁶ | Anyone, in a second. The tests do. |
| 36-bit | 36 | 2¹⁸ | The tests do. |
| 64-bit | 64 | 2³² | A laptop, in hours. |
| 128-bit | 128 | 2⁶⁴ | Nobody yet. Public records are a little over 110 bits. |
| secp256k1, P-256 | 256 | 2¹²⁸ | Nobody, without a quantum computer. |
| Ristretto255 | 253 | 2¹²⁶ | Nobody, without a quantum computer. |

The tests' ladder curves are `y² = x³ + b`, found by complex multiplication: see
[`canary/tests/common/mod.rs`](canary/tests/common/mod.rs). Any curve that
passes the checks is as good.

### What the contract checks

`open` refuses a curve, with a reason, unless its logarithm is as hard as its
size says. Cheaper checks come first.

| Check | Why |
| --- | --- |
| `p` has 32 to 256 bits, and `p ≡ 3 (mod 4)` | A square root is then one exponentiation, which hashing a point needs. |
| `a`, `b` and `g`'s coordinates are below `p` | One curve, one encoding. |
| `4a³ + 27b² ≠ 0` | A singular curve's logarithm is one in the field, or in addition. |
| `g` is on the curve | |
| `n` is within Hasse's bound of `p + 1` | Then a prime `n` with `n·g` the identity is the order of the whole group, and the puzzle point is a multiple of `g`: the rung can be taken. |
| `n ≠ p` | Smart's attack takes an anomalous curve's logarithm in polynomial time. |
| `pᵏ ≢ 1 (mod n)` for `k` up to 100 | The MOV and Frey–Rück attacks move the logarithm into a field of `pᵏ` elements. SEC 1's bound. |
| `p` and `n` are prime | 64 rounds of Miller–Rabin each, with bases hashed from the whole curve. A composite passes a round for at most a quarter of the bases, so it passes all 64 with probability at most 2⁻¹²⁸, and nobody can pick the bases it fools: they are chosen after the curve is. |
| `n·g` is the identity | |

### The point nobody knows

The puzzle point is hashed from the canary's address and the curve's id, which
covers every number of the curve, its generator included: `x` is
`SHA-256(seed ‖ i) mod p` for the first `i` at which `x³ + ax + b` is a square.
Since the opener picks the generator before the point exists, they cannot pick
one whose relation to the point they know. On Ristretto255, the point is the
first such hash that is an encoding of a point.

## A claim

A claim reveals the logarithm, so it takes two blocks:

1. The solver commits to
   `SHA-256(domain ‖ canary ‖ rung ‖ solver ‖ salt ‖ log)`: see `commitment`.
2. In a later block, the solver claims with the logarithm and the salt. The
   contract checks the commitment is from an earlier block, then that `log·g` is
   the puzzle point, and records the fall, pays the bounty, and raises the
   breach if the rung is the largest to fall.

A contract asks `breached(bits)`: whether a rung of at least that many bits has
fallen.

## The account

| Slot | Key | Weight |
| --- | --- | ---: |
| 0 | Ed25519 | 1 |
| 1 | ML-DSA-65 | 2 |

The chain admits a transaction for the account when the weights of the keys
that signed it reach the weight its auth claim asks for, and at least 1. So
either key gets a transaction in, and only one the ML-DSA-65 key signed can
claim 2. `pay` reads the claim: at 2 it pays, and at 1, only while the canary
has seen no fall of the account's trigger size. `retire_classical` removes the
Ed25519 key once one has: anyone may call it, since it only takes away a key
that no longer protects anything.

A trigger of 160 bits is far past any classical record, and far below the 253
of Ed25519's own group: a quantum computer climbing the ladder would cross it
first.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A rigged rung | The contract hashes the point, after the opener has fixed every number of the curve, and refuses each kind of curve with a known shortcut. Composites that fool Miller–Rabin with fixed bases fool none chosen from a hash. | `a_weak_curve_opens_no_rung`, the `curve.rs` tests |
| Copying a claim | Commit-reveal. A commitment names its solver and must be from an earlier block, and a claim reads commitments as its block began. | `a_copied_claim_takes_nothing`, `a_claim_needs_a_commitment_from_an_earlier_block` |
| Blocking a claim | A claim writes no commitment, so re-committing the solver's public commitment in the claim's block conflicts with nothing. | `a_copied_claim_takes_nothing` |
| Paying twice | The fall is written with `set_exclusive`: of two claims on one rung in one block, one lands. | `two_claims_on_one_rung_in_one_block_conflict` |
| Late bounties | Funding refuses a fallen rung. A bounty in the block of the fall lands after the claim read the pot, and `collect` pays it to the solver. | `a_bounty_in_the_block_of_the_fall_goes_to_the_solver` |
| Withdrawn bounties | There is no withdrawal: a bounty that could be taken back before a claim would be no promise. | |
| Heavy calls | The caller pays: `open` checks the curve on its own gas, `claim` checks the commitment before multiplying, and both are bounded by the 256-bit cap. `OPEN_GAS` and `CLAIM_GAS` are about twice the costliest measured. | RV32 tests |
| Storage griefing | A non-refundable item fee in native tokens for each item stored: a rung and its pot, a commitment, a fall and a breach. `item_fee_needed` sizes it for the largest item, a 256-bit curve's rung, and a test pins that size. The founder pays for the canary's own items, the Ristretto255 rung's pot among them, by sending it native tokens before it starts. | `callers_pay_for_what_they_store`, `the_largest_item_fits_the_fee`, `the_founder_pays_for_the_ristretto255_rungs_pot` |
| An attacker's Ed25519 signature | Once the canary has seen a fall of the trigger's size, the account refuses what the Ed25519 key alone signed, from the next block. Retiring the key keeps the chain from admitting such transactions at all. | `after_the_fall_only_the_post_quantum_key_pays`, `anyone_retires_the_ed25519_key_after_the_fall` |
| A false alarm | A canary that wrongly reports a fall moves accounts onto the key they already hold. They lose the convenience of Ed25519, not their funds. | |

What it does not protect against:

- Someone who can take Ed25519 logarithms may prefer to steal than to claim. The
  canary's value is in the rungs below the curves that matter: progress up the
  ladder is public before they fall, and accounts set their trigger below them.
- Rungs on one curve, or on isomorphic curves, share precomputation: whoever
  solves one solves the next for less. Each is still a logarithm of its size.
- A claim held up in the mempool can be copied, since commit-reveal covers only
  the block it lands in. So can one a producer censors.
- Two falls that both raise the breach in one block conflict, and one waits a
  block.
- The account refuses the Ed25519 key from the block after the fall; a
  transaction in the block of the fall reads the canary as that block began.
- The currency is trusted, as in any bounty.

## Try a change

1. In `claim`, delete the commitment once it is used, to tidy storage:
   `self.commitments.at_mut(&digest).delete();` (import
   `thruput_sdk::storage::deletable::Deletable`). Run
   `cargo test -p canary --test test copied`. Mallory re-commits Alice's
   commitment ahead of her claim, in its block, and now the claim's delete
   conflicts with Mallory's write: Mallory can keep any claim out of its block.
2. In the account, give the Ed25519 key weight 2. Run
   `cargo test -p canary-account initialize`: the Ed25519 key alone now
   reaches the weight only the post-quantum key should.
