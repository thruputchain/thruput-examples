# Chorus: a treasury that pays when enough members approve, and nobody learns which

A shared treasury for a group: a mutual-aid fund, a union's strike fund, a
grants committee, a newsroom. Anyone may propose a payment from it, and it
pays once a quorum of members approve. **Nobody learns which members
approved**: not the proposer, not the other members, not the chain. A
multisig shows who signed; a chorus shows only how many.

Each approval is a **linkable ring signature** over the whole roll of members.
It proves that one of them signed, without saying which. It also carries a
**tag** that is the same every time one member approves one motion, so each
member counts once. A member's tags on two motions cannot be linked to each
other, or to their key, by anyone without their secret key.

The organizer enrolls the members' Ristretto255 public keys, up to 256, and
can seal the roll. Anyone may fund the treasury. A proposal names who to pay,
how much, and when approvals close, and fixes its ring: the roll as it stands.
A member signs off chain, and anyone may send the approval. Once a motion has
the quorum's approvals, anyone may make it pay.

What makes it a Thruput example:

- **The chain checks a ring of 256 keys in one transaction.** Each key costs
  two calls to the runtime's `ristretto255_msm` host call, so an approval with
  the largest ring is 512 host calls and 30 million gas, well under the
  billion a transaction may use. Where a transaction can afford only a few
  elliptic-curve operations, anonymous groups need zero-knowledge proofs
  instead, with their circuits, setups and provers. Here a member's wallet
  signs in a fraction of a second, with nothing but a curve library.
- **What an approval costs says nothing about who signed it.** Every approval
  walks the whole ring, in the same steps, so the first member's costs exactly
  what the last member's does (`what_approving_with_a_full_ring_costs`).
- **Approvals from a crowd land in one block.** An approval writes only its own
  tag. It adds one to its motion's count, and takes its tip from its motion's
  escrow, and both are `Balance`s: additions and subtractions merge. Two
  approvals with one tag write it exclusively, so one lands.

Read [Counter](../counter/README.md) and [ERC20](../erc20/README.md)
first. [Voting](../voting/README.md) shows a poll whose voters are public.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/ring.rs`](src/ring.rs) | The ring signature: how a member signs, how the chain checks it, and what a challenge is bound to. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: the roll, the treasury, motions, approvals, tips, and fees. |
| [`tests/common/mod.rs`](tests/common/mod.rs) | A signer written apart from the contract, on `curve25519-dalek`, as a wallet would sign, and a chorus to sign for. Its members' keys are hashed from their names, for the tests only. |
| [`tests/test.rs`](tests/test.rs) | Native tests: approving and paying, one approval a member, forgeries, the roll, tips, and fees. |
| [`tests/test_rv32.rs`](tests/test_rv32.rs) | Gas for a full roll, in the RV32 guest. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p chorus --locked
```

Expected: **25 tests pass**, and 2 RV32 tests are ignored natively. The
expected exceptions can appear in the test output; the final result is what
determines success. The native runtime takes a few milliseconds a host call,
so the tests take about half a minute.

To run the RV32 tests, which build the contract for the guest and measure gas
at a full roll of 256:

```sh
thruput test -p chorus
```

## How an approval works

A member's key is `P = x·G`, for a secret scalar `x`. Each motion has a
**base point** `H`, which the contract hashes from the motion's id when it is
proposed, so that nobody knows its logarithm. A member's tag on that motion is
`T = x·H`.

To approve, the member builds a ring of challenges around every key on the
motion's ring, as [`src/ring.rs`](src/ring.rs) sets out. Each step hashes two
points, `s·G + c·P` and `s·H + c·T`, into the next challenge. Anyone can take
those steps, but only someone who knows the `x` of one of the keys can make
the last step lead back to the first challenge. And the steps look alike at
every key, so the ring does not say which key it closed at.

The approval is the tag, the first challenge and one response for each key:
32 bytes each, 8 KiB for a ring of 256. The contract walks the ring with two
host calls a key, reading the keys 32 to an item.

- **A member counts once.** A member who signs again draws new responses, but
  the tag is the same, so the contract refuses it (`a_member_approves_a_motion_once`).
- **Tags do not link motions.** Another motion has another base, so another
  tag (`tags_differ_from_motion_to_motion`). Telling whether two tags are one
  member's is as hard as the decisional Diffie-Hellman problem in Ristretto255.
- **An approval counts only where it was signed.** Every challenge is bound to
  the network, the contract, the motion, the ring's size and the tag
  (`an_approval_counts_only_where_it_was_signed`).
- **A motion keeps its ring.** The roll only grows, and a motion's ring is its
  first members when the motion was proposed, so a member enrolled later counts
  only for later motions (`a_motion_keeps_its_ring`). The organizer may seal
  the roll, so that members can check every key on it once.

## Who sends an approval

An approval says nothing of who sent it. A member who sends their own from an
account known to be theirs gives their name away. So anyone may send an
approval, and each one pays its sender a **tip**.

The proposer escrows a tip for every member of the ring when proposing. Each
approval takes one, and the proposer gets back what is left once the motion
has paid or closed (`the_proposer_gets_back_what_tips_did_not_spend`). A
member hands their signed approval to a relayer, over any channel, and the
relayer sends it for the tip. The tips come from the proposer, not the
treasury, so nobody can drain the treasury by proposing motions and approving
them for the tips.

A relayer who copies an approval it sees on its way to the chain takes the tip
from the one who first sent it. The approval lands either way.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Approving twice | The tag is the same every time a member approves a motion, and is counted once | `a_member_approves_a_motion_once` |
| One approval sent twice in one block | The tag is written with `set_exclusive`: one lands | `one_tag_twice_in_one_block_lands_once` |
| Forged approvals | Only a member's secret key closes the ring. The host call takes only canonical scalars and points | `forged_approvals_are_refused` |
| Replaying an approval elsewhere | Challenges are bound to the network, contract, motion, ring size and tag | `an_approval_counts_only_where_it_was_signed` |
| Members added to pass a motion | A motion's ring is fixed when it is proposed; the organizer may seal the roll | `a_motion_keeps_its_ring`, `the_organizer_keeps_the_roll` |
| Paying twice | A motion is marked paid with `set_exclusive`: of two executions in one block, one lands | `a_motion_pays_once` |
| Paying more than the treasury holds | Each payment takes from a `Balance`, which the runtime keeps from going below zero, against the treasury as the block began | `the_treasury_pays_only_what_it_holds` |
| Draining the treasury with tips | Tips come from the proposer's escrow, at most one for each member of the ring | `the_proposer_gets_back_what_tips_did_not_spend` |
| Storage griefing | Each call pays the item fee for what it stores, at the network's prices: the organizer for the roll's pages, the proposer for a motion and its counters, and an approval's sender for its tag | `everyone_pays_for_what_they_store`, `the_items_fit_their_sizes` |
| Heavy calls | At most 256 members. An approval's cost grows with its ring, is the same for every signer, and is measured at the largest | `tests/test_rv32.rs` |

Gas, from `thruput test -p chorus` (SDK 0.67.0, CLI 0.49.1), with storage
priced and a roll of 256:

| Call | Gas |
| --- | ---: |
| Approve | 30.0M |
| Refuse a forged approval | 29.8M |
| Enroll 256 keys in one call | 11.7M |
| Propose | 0.49M |
| Execute | 0.21M |
| Release the escrow | 0.17M |

Nearly all of an approval is its 512 host calls, about 56,000 gas each.
`APPROVE_GAS` is 60M, about twice an approval. A forgery costs its sender
nearly as much as an approval, since the ring fails to close only at the end.
The contract's RV32 code is 41 KiB, of the chain's 64 KiB.

What the design does not protect against:

- **The organizer owns the roll.** An organizer who enrolls keys of their own
  can approve with each of them. Members should check that every key on the
  roll belongs to someone they know, and the organizer should seal it.
- **A leaked key unmasks its member.** Anyone who learns a member's secret key
  can compute their tag on every motion, past and future. A quantum computer
  that takes logarithms in Ristretto255 can find every member's key from the
  roll, and so unmask every approval ever made. The anonymity is only as
  lasting as the discrete-logarithm problem.
- **A member can prove how they approved.** A member can reveal their tag on a
  motion, and prove it is theirs, so approvals can be bought or coerced.
- **Small rings and full turnouts.** The ring is the anonymity set. In a ring
  of three, an approval says a lot. If every member approves, everyone knows
  who did.
- **Everything around the transaction.** The sender's account, the time an
  approval arrives, and the network path it takes can all point at a member.
  Send through a relayer, and not the moment the motion is discussed.
- **Relayers can refuse.** A relayer may decline to send an approval. A member
  can try another, or send it from a fresh account.
- **The count is public as it grows.** Anyone can watch approvals arrive.
- **The host call is experimental.** On a chain that does not offer
  `ristretto255_msm`, no approval can be checked.

## Try a change

1. In `Chorus::approve`, write the tag with `set` instead of `set_exclusive`.
   Run `cargo test -p chorus twice_in_one_block`: the same approval, sent by
   two relayers in one block, writes the same tag twice. Identical writes
   merge, so both land, and the member is counted twice.
2. In `Chorus::execute`, mark the motion paid with `set` instead of
   `set_exclusive`. Run `cargo test -p chorus pays_once`: two executions in
   one block write the same record, both land, and the motion pays twice.
3. In `Chorus::propose`, hash every motion's base point from the same seed:
   change `base_seed(&id)` to `base_seed(&SHA256Hash::default())`. Run
   `cargo test -p chorus tags_differ`: a member's tag is now the same on every
   motion, so anyone can tell which motions one member approved, and a member
   who has approved one motion can approve no other.
