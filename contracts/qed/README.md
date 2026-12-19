# QED: a library of theorems the chain checks, and bounties for proofs

A proof checker on chain. The library starts with axioms. Anyone adds a theorem
by proving it, and the contract checks every step before it records the
theorem and who proved it. Proofs cite the theorems already there, so the
library grows by building on itself. Anyone may offer a bounty on a formula
that is not a theorem yet. The first to prove it is paid, with no judge and
nobody to trust: the proof checks or it does not.

The logic is classical propositional logic, in Łukasiewicz's Polish notation,
with his three axioms and modus ponens. Every operator comes before its
operands: `C` is implication, `N` is negation, and `p` to `z` are variables. So
`CpCqp` is p → (q → p). A formula needs no brackets, and no formula is the
start of another. That makes modus ponens a byte comparison: from `a` and
`Cab`, check that the bytes after `C` start with `a`, and what follows is `b`.
A proof is text, its steps separated by whitespace:

```text
use 1 CCpCCpppCCpCppCpp     1. an instance of axiom 2
use 0 CpCCppp               2. an instance of axiom 1
mp 2 1                      3. from 2 and 1: (p → (p → p)) → (p → p)
use 0 CpCpp                 4. an instance of axiom 1
mp 4 3                      5. from 4 and 3: p → p
```

What makes it a Thruput example is what the library asks of the chain:

- **Checking a proof in one transaction.** A proof may be 8 KiB of text and
  512 steps, citing 16 theorems. The contract checks it without copying a
  formula, in time proportional to its length, for at most 1.2 million gas in
  the RV32 guest. Memory is the limit, not gas: the proof, the cited theorems
  and the stack all fit in the guest's 64 KiB. Bigger results come from proving
  lemmas in transactions of their own and citing them.
- **A library a crowd adds to at once.** Proving writes only the new theorem,
  and adds one to the citation count of each theorem it cites. Additions merge,
  so thirty proofs that all cite identity land in one block. Two proofs of one
  theorem conflict, and one lands.
- **Bounties that settle themselves.** A bounty pays whoever proves its formula
  in a block before it expires. Offers on one formula from many sponsors land
  in one block, and so do claims of different bounties: each takes its amount
  from the library's balance, and the token checks the total when they commit.

Read [Counter](../counter/README.md) and [Airdrop](../airdrop/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p qed --locked
```

Expected: **30 tests pass**, in two files.
[`tests/logic.rs`](tests/logic.rs) runs the logic on its own. Formulas are read
operator first, instances replace each variable by one formula, and modus
ponens compares bytes. Truth tables computed 32 rows at a time agree with ones
computed row by row, over 3,000 random formulas. The identity proof proves
identity, each flaw in a proof has a name, and a proof's `mp` steps compare a
bounded number of bytes. Over hundreds of random proofs from the axioms, and
twenty random changes of a byte in each, whatever the checker accepts is a
tautology.

[`tests/test.rs`](tests/test.rs) runs the contract. A proof adds its theorem in
canonical form, and the library builds on its own theorems up to double
negation, which wins a bounty. A proof needs a commitment from an earlier
block, and a copied proof proves nothing for the copier. A flawed proof is
refused with the reason. Two proofs of one theorem in one block conflict, and a
crowd citing one theorem lands in one block, with storage free and priced. A
bounty must be for a tautology, pays once, belongs to a proof before its
expiry, and goes back to its sponsor if nobody wins it. A library starts only
on sound axioms. Callers pay for what they store.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the two RV32 artifacts the guest tests load, and
run them:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p qed
thruput test -p qed
```

They run, in the RV32 guest:

| Run | Text | Gas |
| --- | ---: | ---: |
| Prove identity, in 5 steps | 63 bytes | 206k |
| Prove a syllogism, in 7 steps | 140 bytes | 210k |
| Prove double negation, in 13 steps citing 5 theorems | 244 bytes | 336k |
| Prove in 512 steps, the most | 7,283 bytes | 586k |
| Prove in the longest text, citing 16 theorems of 255 symbols | 8,192 bytes | 1.17M |
| Prove in 42 `mp` steps that each compare a 1,533-symbol formula, the most comparing | 4,923 bytes | 948k |
| Offer a bounty on a tautology of 255 symbols and 11 variables | | 546k |

## How the library grows

From [the library test](tests/test.rs), a library on Łukasiewicz's axioms:

| Axiom | Formula | Reads |
| --- | --- | --- |
| A1 | `CpCqp` | p → (q → p) |
| A2 | `CCpCqrCCpqCpr` | (p → (q → r)) → ((p → q) → (p → r)) |
| A3 | `CCNpNqCqp` | (¬p → ¬q) → (q → p) |

1. A sponsor offers a bounty on double negation, `CNNpp`: ¬¬p → p. The contract
   checks its truth table first, so it knows a proof exists.
2. Alice proves identity, `Cpp`, from A1 and A2, in the five steps above.
3. Bob proves a syllogism, `CCqrCCpqCpr`, from A1 and A2, in seven steps. The
   library keeps it as `CCpqCCrpCrq`, with its variables renamed in the order
   they appear, so that a theorem under other names is the same theorem.
4. Carol proves double negation in thirteen steps, citing the three axioms,
   Alice's identity and Bob's syllogism. From A1, ¬¬p gives ¬¬¬¬p → ¬¬p, and
   A3 twice turns that into ¬¬p → p. Bob's syllogism chains the three
   implications, and A2 with Alice's identity merges the two ¬¬p into one.
5. Anyone claims the bounty, and it goes to Carol, the theorem's author.

Every step has a reason the checker can test:

- `use k f`: `f` is an instance of cited theorem `k`, counting from 0. The
  checker reads the theorem once, and each variable must stand for one formula
  everywhere it appears.
- `mp i j`: step `j` is `C` followed by step `i`'s formula. What follows is the
  new step's formula.

The last step is what the proof proves. Every cited theorem must be used, and
none twice.

## Why it holds up

- **The library proves nothing false.** Every axiom must be a tautology, which
  `initialize` checks with a truth table. Instances of a tautology are
  tautologies, and modus ponens takes two to a third, so every theorem is one.
  A founder cannot start a library with an axiom that proves anything, and
  then win every bounty offered in it.
- **Every bounty can be won.** `offer` refuses a formula that is not a
  tautology, since no proof of it exists. From Łukasiewicz's axioms, every
  tautology has a proof. A library on other axioms may not prove them all; a
  sponsor reads the axioms before offering.
- **Nobody can copy a proof.** A commitment is the hash of the library, the
  prover, a salt and the proof, so it is no use to anyone else, and Mallory
  committing to Alice's hash gets her nothing. Committing it again in the block
  of Alice's proof does not stop her either, since a proof reads the
  commitments as its block began. A proof needs a commitment from an earlier
  block, so by the time a copier could commit to a proof seen in Alice's
  transaction, the theorem is Alice's.
- **The prover pays for the check.** The contract checks a proof inside
  `prove`, on its own gas, and checks the commitment before the proof. Every
  bound is fixed: 8 KiB of text, 512 steps, 16 cites, 256 symbols in a theorem.
  An `mp` compares its first step's formula, so one long formula used by many
  steps would be compared by each; `mp` steps may compare 64 KiB in all, eight
  times the text. The costliest proofs take 1.17 and 0.95 million gas, and
  `PROVE_GAS` is about twice their sum. A prover finds flaws for free first, by
  simulating `check`.
- **Proofs do not conflict.** A proof writes only its own theorem, under its
  id, the hash of its canonical formula, so there is no counter of theorems to
  fight over. Citation counts are additions, which merge.
- **Once is once.** A theorem and a bounty are each written with an exclusive
  lock, so a second in the same block conflicts. A claim and a refund each
  delete the bounty exclusively. Two plain deletes of one key would not
  conflict.
- **Time decides a bounty.** A theorem records the time of its block. If that
  is before the bounty's expiry, the bounty is the author's, whenever anyone
  claims it; if not, it goes back to the sponsor. A claim and a refund can
  never both apply.
- **Callers pay for what they store.** A commitment, a theorem, a citation
  count a proof may be the first to write, and a bounty each cost one item fee,
  in native tokens, sized by [`item_fee_needed`](src/implementation.rs) for the
  largest item: a theorem of 256 symbols, 300 bytes. The fee is not refunded.
  When a bounty is deleted, what its item gives back stays with the library,
  for later items.
- **Nothing can stay stuck.** A bounty nobody wins goes back to its sponsor
  after it expires, and anyone may claim a bounty that was won, for its author.

What it does not protect against:

- **Tokens are trusted.** The currency is whatever token the founder names.
  The native token is refused, because the library's own native tokens pay for
  its storage.
- **Block producers choose what to include.** One can leave a proof out of a
  block, or hold it back until a bounty expires. Prove well before the expiry.
- **A held-up proof can be copied.** If Alice's proof is seen but left out of
  blocks, Mallory can commit to it in her own name, and prove it once her
  commitment is a block old. Commit-reveal stops a copy made in the block a
  proof lands in, not one made while it waits.
- **Citation counts can be bought.** Anyone can register theorems that cite
  their own, each paying the item fee. A count says how often a theorem is
  cited, not by whom.
- **A search can win.** A tautology always has a proof, and a program can find
  one by Kalmár's construction or by search. A bounty pays for a proof, not for
  insight.

### Why citing is free

The library could charge for each citation and pay the author, but the charge
would be easy to avoid. Whoever cites a theorem once can register a copy that
is not quite the same, such as the theorem as the consequent of an axiom
instance, and set no price on it. Everyone else cites the copy, at the cost of
two more steps. So the library records who proved what and counts citations,
and pays only bounties, which a sponsor offers for a specific formula.

## Use it

The founder deploys the contract and calls `initialize(terms, axioms)` in one
transaction, with the axioms as formulas: [`LUKASIEWICZ`](src/implementation.rs)
for the library in these tests. On a network that prices storage, they first
send the contract's address native tokens for its own items: its terms, the
axioms' ids, and one item per axiom. They set `item_fee` to at least
`item_fee_needed(base, per_byte)`, from `baseDataItemCost` and
`bytestringCostPerByte` in the RPC's storage costs.

Callers grant the contract an allowance on the native token for item fees, and
sponsors one on the currency for their bounties.

To prove a theorem, write the proof, and simulate `check(proof)` until it
returns the theorem. Pick a random 32-byte salt, and call `commit(hash)` with
the hash [`commitment`](src/implementation.rs) describes: SHA-256 of
`thruput-examples/qed/commitment`, the library's address, your own address and
the salt, then the number of cites as one byte, each cite's id, and the proof's
text. A block or more later, call `prove(proof, salt)` with a gas limit of
`PROVE_GAS`. A theorem's id is the SHA-256 of its canonical form; `id_of`
computes it, and `theorem(id)` reads it.

To offer a bounty, call `offer(formula, amount, expiry)` with a gas limit of
`OFFER_GAS`; `is_tautology` checks the formula first. Once the formula is
proven, anyone calls `claim(id, sponsor)`, and the author is paid. After the
expiry, if nobody proved it in time, the sponsor calls `refund(id)`.

## Read

1. [`logic.rs`](src/logic.rs): the notation, instances, modus ponens,
   canonical forms, truth tables 32 rows at a time, and `check`, which keeps
   every step's formula as a slice of the proof's text.
2. [Implementation](src/implementation.rs): `prove` for the commitment, the
   check, the theorem's exclusive write and the citations that merge; `offer`
   for the truth table; `claim` and `refund` for the exclusive deletes and the
   expiry.
3. [Logic tests](tests/logic.rs): the soundness test changes bytes of random
   proofs, and checks that whatever is still accepted is true.
4. [Native tests](tests/test.rs): the proofs of identity, a syllogism and
   double negation, written out. `env.transaction().build()` executes several
   transactions before any commits, which is how a test puts them in one
   block; `conflicts` shows why a transaction was left out.
5. [RV32 tests](tests/test_rv32.rs): proofs at each limit, in the guest.

## Try a change

In `prove`, replace `entry.set_exclusive(...)` with `entry.set(...)` and rerun.
`two_proofs_of_one_theorem_in_one_block_conflict` fails: both proofs commit,
and the theorem is written twice, its citations counted twice.

In `claim`, replace `delete_exclusive()` with `delete()` and rerun.
`a_bounty_pays_once` fails: both claims commit, and Alice is paid twice, the
second time out of another sponsor's bounty.

Write a proof of Peirce's law, `CCCpqpp`, and win the bounty that
`a_bounty_nobody_wins_goes_back_to_its_sponsor` offers on it. Identity, the
syllogism and double negation help as lemmas.
