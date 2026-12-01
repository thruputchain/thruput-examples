# Adversary: a neural network the chain runs, and a prize for fooling it

A bounty on an image classifier. The publisher uploads a small neural network,
a few *points* -- images the network gets right -- and a prize for each. Until
the deadline, anyone who finds an image *within reach* of a point that the
network gets wrong is paid that point's prize. Within reach means what the
terms say: each pixel moved by at most `epsilon`, and at most `max_changed`
pixels moved at all. The contract runs the network to check the claim. There
is no judge and no oracle.

Finding inputs like these is how a network's robustness is tested: the
smallest change to an image that changes what a network sees in it. Research
challenges run this as a leaderboard someone keeps off chain, and pay out on
their word. Here the network is the judge, and the payout is a transaction.

What makes it a Thruput example is what a claim asks of the chain:

- **A neural network in a transaction.** A claim reads up to 150 chunks of
  weights from storage and does up to 149,504 multiplications, in the RV32
  guest, in 8.8 million gas: the largest model the contract accepts, 784
  inputs (a 28 × 28 image) and four layers of 128. A model with one hidden
  layer of 64, the size of a classic MNIST classifier, takes 3.2 million. The
  network never has to fit in the guest's 64 KiB of memory: the contract reads
  it a chunk at a time.
- **Claims a crowd makes at once.** A claim writes only its point's record, so
  claims on different points land in one block, in any order. Two on one point
  conflict, and one lands.
- **Commitments that pay for themselves, exactly.** A claim reveals its input,
  so it has to be committed to a block earlier. Anyone can commit, so each
  commitment pays a fee equal to what it stores, and the bounty's own native
  tokens never go down.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p adversary --locked
```

Expected: **24 tests pass**, in two files, and two RV32 tests are ignored.
[`tests/model.rs`](tests/model.rs) runs the network on its own, against a plain
version of the same arithmetic over hundreds of random models. Its sums can't
overflow at their largest, a tie goes to the lowest class, and a hidden layer
clamps to a byte. [`tests/test.rs`](tests/test.rs) runs bounties on a model
that says which half of an 8 × 8 image is brighter. An input that fools it near
the boundary wins its point; the strongest attack the terms allow fails on a
point far from it. A claim needs a commitment from an earlier block. A copied
claim pays only its finder, even one that commits and claims in a single
transaction. A claim stays within reach of its point. A point pays once, and
claims on different points land in one block. A change to the model and a
point conflict, so no point is checked against a model about to change. The
deadline
returns the rest to the publisher, who can take nothing back before it. Under
the network's storage prices, commitments and claims leave the bounty's native
tokens where they were. Expected exceptions can appear in the output; the
final result is what determines success.

With the CLI installed, build the two RV32 artifacts the guest tests load, and
run them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p adversary
thruput test -p adversary
```

Expected: **2 tests pass**. They run a bounty from start to claim on the
largest model and two smaller ones, and print what each step cost.

## Read

1. [The model](src/model.rs): the integer arithmetic a network is run with,
   and how [`classify`](src/model.rs) reads the weights a chunk at a time,
   through a closure, so the same code runs on storage in the contract and on
   an array in the tests.
2. [The contract](src/implementation.rs): `upload`, `set_biases`, `add_point`
   and `open` for the publisher; `commit` and `claim` for everyone else;
   `reclaim` after the deadline.
3. [Model tests](tests/model.rs), [contract tests](tests/test.rs), and the
   [RV32 tests](tests/test_rv32.rs).

## The model

A network is up to four fully connected layers, each of up to 128 outputs. Its
input is an image of up to 784 pixels, each a byte. Output `j` of a layer is
`bias[j] + Σ weight[j][i] × input[i]`, with each weight an `i8`. A hidden layer
passes on that sum shifted right by the layer's `shift` and clamped to a byte:
a ReLU, scaled. The last layer's sums are the scores of the classes, and the
answer is the class with the highest score, the lowest on a tie.

That is an int8-quantized network with power-of-two scales. A publisher trains
in floating point, quantizes, and checks the result bit for bit off chain,
because every step is an integer one. [`classify`](src/model.rs) is the whole
definition.

The weights are stored in chunks of 1,000, layer by layer, and within a layer
output by output. A view returns one chunk whole, so anyone can download the
model, and `classify` is a view too: anyone can query the model by simulating
the call, without a transaction.

## How a bounty runs

1. **The publisher** deploys the contract and calls `initialize(terms)` in one
   transaction, so no one else can. On a network that prices storage, they
   first send its address native tokens for its own items: the terms, a chunk
   for every 1,000 weights, the biases, and two records for each point.
2. They `upload` the weights, up to eight chunks a call, and `set_biases` for
   each layer. Each change takes the bounty's record exclusively, so changes
   go in one transaction or a block apart. Then they `add_point(input, label)`
   for up to 32 points. The contract runs the model on each, and refuses a
   point it gets wrong. From the first point on, the model can't change.
3. They grant the contract an allowance of the prize token, and `open`: the
   contract takes a prize for each point, and holds it until the deadline.
4. **A claimant** downloads the model and the points, and searches for an
   input off chain. When they find one, they make a commitment to it: the
   SHA-256 of the XDR of an [`Entry`](src/implementation.rs) naming the bounty,
   themselves, the point, the input and a random salt. They `commit` it,
   paying the commit fee in native tokens on an allowance they grant the
   contract.
5. In a later block, they `claim(point, input, salt)`, with `CLAIM_GAS`. The
   contract checks the commitment, checks that the input is within reach of
   the point, and runs the model. If the model gets it wrong, the claimant is
   paid, and a `Fooled` event records the input.
6. **At the deadline**, claims stop, and anyone may `reclaim`: the publisher is
   sent what is left.

## What it protects against

- **Copied claims.** A claim reveals its input, and anyone watching could
  submit it as their own. But a claim must match a commitment from an earlier
  block, and the commitment names the claimant. A commitment records the
  block it was made in, because a transaction sees its own writes: one that
  commits and claims at once would otherwise pass. To claim a copied input,
  someone would have to commit to it in their own name and wait a block, and
  by then the finder has been paid. (`a_copied_claim_pays_only_its_finder`)
- **A publisher taking the prizes back.** The prizes are held from `open` to
  the deadline, and nothing but a claim sends them anywhere. The model and the
  points can't change once the bounty opens.
  (`the_publisher_cannot_take_the_prizes_back_early`)
- **Points the model gets wrong already.** `add_point` runs the model, so every
  prize is for an input the model gets right. It runs the model as its block
  began, so a change to the model in the same block would go unchecked: both
  take the bounty's record exclusively, and one is left out.
  (`a_point_is_one_the_model_gets_right`, `a_model_change_and_a_point_conflict`)
- **Paying a point twice.** A claim writes its point's record exclusively. Two
  claims on one point in a block conflict, and one lands; a later one is
  refused. (`a_point_pays_once`)
- **Storage spam.** Anyone can commit, and each commitment is stored. The
  commit fee pays for exactly that: an 8-byte item, the height of the block
  it was made in. It is stored as bytes, not an integer, because an integer
  is stored as a varint, whose size grows with its value. A claim stores
  nothing new: it overwrites the record `add_point` paid for. So nothing done
  after the bounty opens spends its native tokens, and a committed claim can
  always be stored. (`commitments_pay_for_their_storage`)
- **Unbounded work.** The limits on a model's size bound what a claim reads and
  computes, and the RV32 tests measure the largest. A claim writes one record.

## What it does not protect against

- **The publisher chooses the model and the points.** The contract checks the
  model is right on each point, not that it is any good. A model that answers
  the same class for every image is perfectly robust. Look before you search.
- **Within reach is not the same image.** Move enough pixels far enough, and
  an image of a 3 becomes an image of an 8, and a model that calls it an 8 is
  right. The terms define the game; a publisher who sets them loosely pays for
  it.
- **The publisher can race for its own prizes.** It knows the model first, and
  can claim a point it knows is fragile. It gets back only its own prize, and
  the claim is public: the model has been fooled, whoever claimed it.
- **The commit fee is the publisher's to set.** The contract can't read the
  network's storage prices. Check that the fee is at least
  `commit_fee_needed(base, per_byte)` at the network's prices before you
  search. A lower fee lets commitments spend the bounty's native tokens, until
  none are left to store more. Claims already committed still land, because a
  claim stores nothing new.
- **Block producers choose what to include.** A commitment stops anyone copying
  a claim they see waiting; it does not stop a producer who holds the claim
  back for a block, commits to its input in their own name, and claims first.
- **Tokens are trusted.** The prize is whatever token the publisher names. The
  native token is refused, because the bounty's own native tokens pay for its
  storage.

## Use it

`initialize(terms)` takes the model's shape, `epsilon` (1 to 255),
`max_changed` (1 to every pixel), the prize token and amount, the deadline,
and the commit fee. Then, as the publisher: `upload(first_chunk, weights)`,
`set_biases(layer, biases)`, `add_point(input, label)`, `open()`.

Anyone: `commit(commitment)`, then `claim(point, input, salt)` in a later
block, before the deadline. After it, `reclaim()`.

Views: `bounty()`, `weights(chunk)`, `biases(layer)`, `point(point)`,
`fooled_by(point)`, `committed(commitment)`, `classify(input)`. In Rust,
`commitment(&entry)` computes a commitment, and `model::classify` runs a model
off chain.

## Try a change

1. In `claim`, build the `Entry` with `claimant: ContractAddress::default()`
   instead of the caller, and do the same in the tests' `Fixture::entry`.
   Rerun: `a_copied_claim_pays_only_its_finder` fails. With no name in the
   commitment, Mallory's copy of Alice's claim matches Alice's commitment, and
   lands.
2. In `commit`, stop collecting the fee. Rerun:
   `commitments_pay_for_their_storage` fails. Each commitment now costs the
   bounty's reserve the price of an 8-byte item, 12,080 at the stock prices
   the tests use, and 24 of them cost 289,920.
