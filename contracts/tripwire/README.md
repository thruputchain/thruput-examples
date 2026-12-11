# Tripwire: a bug bounty the chain judges and pays by itself

A bug bounty is usually a promise and a committee. A hunter who finds a bug
reports it privately, then waits while the project decides whether it counts,
how bad it is, and what to pay. A hunter who doubts the answer can take what
the bug lets them take instead.

A tripwire is a bounty whose terms are code. The sponsor names the code of a
system, here a vault and the token it holds, and writes a harness: a contract
that sets up a fresh copy of the system, gives an attacker what any user could
have, and afterwards says whether a property still holds, here "a depositor
gets back what they put in". Anyone may add to the bounty.

A hunter who finds a bug writes it as an exploit contract, and claims with it.
In one transaction, the tripwire deploys a fresh copy of the system, a fresh
harness and the exploit. The harness sets the copy up, the exploit attacks it,
and the harness checks it. If the property no longer holds, the tripwire trips
and pays the hunter the bounty. If it holds, the claim fails and leaves nothing
behind, not even the exploit's code. Nobody decides whether the bug counts: the
chain runs it.

A tripwire is also a circuit breaker. Contracts running the covered code ask it
whether it has tripped. The example vault stops taking deposits once it has,
which is how its bug takes money, and lets everyone redeem. The transaction that
proves the bug and pays the hunter is the one that stops the deployed vault.

What makes it a Thruput example:

- **The exploit travels with the claim.** A Thruput transaction carries the
  code of contracts it may deploy, and the code reaches the chain only if a
  frame deploys it. The hunter attaches the exploit to the claim, so the
  exploit is public once the claim lands, and never if the claim fails.
- **A sandbox in one transaction.** A contract deploys others from their code
  hashes, at addresses it derives, and calls them through interfaces. A claim
  deploys four contracts, sets them up, attacks them and checks them for 0.7
  million gas.
- **Gas decides nothing.** A call can be given an exact gas budget. The
  harness's check gets the terms' budget whatever the exploit left, so a hunter
  cannot fail a check by starving it. The runtime refuses reentrant calls, so
  the exploit cannot call back into the claim.
- **A breaker everyone reads at once.** Every deposit asks the tripwire whether
  it has tripped, and reads do not conflict, so no deposit waits on another.
  Funding adds to a pot whose additions merge, so a crowd of funders lands in
  one block.

Read [Counter](../counter/README.md),
[Cross-call](../cross-call/README.md),
[error handling](../error-handling-caller/README.md),
[Token factory](../token-factory/README.md) and
[Canary](../canary/README.md) first.

## Read in this order

| Folder | Crate | What it does |
| --- | --- | --- |
| [`tripwire/src/interfaces.rs`](tripwire/src/interfaces.rs) | `tripwire` | The two interfaces: the sponsor's harness, and the hunter's exploit. |
| [`tripwire/src/implementation.rs`](tripwire/src/implementation.rs) | `tripwire` | The tripwire: bounties, notices, commitments, claims and the breach. |
| [`vault/src/implementation.rs`](vault/src/implementation.rs) | `tripwire-vault` | The system under test: a vault of a token, with a bug, that stops taking deposits when its tripwire trips. |
| [`vault-harness/src/implementation.rs`](vault-harness/src/implementation.rs) | `tripwire-vault-harness` | The sponsor's harness: a depositor gets back what they put in. |
| [`donation/src/implementation.rs`](donation/src/implementation.rs) | `tripwire-donation` | The hunter's exploit, which breaks the vault. |
| [`overdraw/src/implementation.rs`](overdraw/src/implementation.rs) | `tripwire-overdraw` | An exploit that fails, for the tests. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p tripwire --locked
```

Expected: **18 tests pass**, and 5 RV32 tests are ignored.

[`tripwire/tests/test.rs`](tripwire/tests/test.rs) runs the five contracts
together. A claim with the donation exploit trips the tripwire and takes the
bounty, and the broken copy stays on chain: the exploit's one share owns the
harness's deposit. A claim with an exploit that breaks nothing fails, and none
of the contracts it deployed is left. Once the tripwire trips, the guarded vault
takes no deposits and pays every redemption. A deposit in the block of the trip
lands, and a vault takes no guard that does not cover its code. A claim needs a commitment from an earlier block, a
copied claim takes nothing, and of two claims in one block, one lands. Thirty
funders fund the bounty in one block. A funder takes their part back only after
a notice, adds nothing under it, and a withdrawal and a claim in one block do
not both land. A bounty that lands in the block of the trip goes to the hunter.
The harness takes calls only from its tripwire. Callers pay for what they store,
and a claim pays the storage of the contracts it deploys.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest tests load, and run
them:

```sh
thruput build -p erc20 -- -F metadata
for p in tripwire tripwire-vault tripwire-vault-harness tripwire-donation tripwire-overdraw; do
    thruput build -p "$p"
done
thruput test -p tripwire
```

Expected: **5 tests pass**. They run, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| A claim that trips: four deployments, the setup, the donation, the check, the breach and the bounty | 0.69M |
| A claim the harness refuses, after the overdraw | 0.72M |
| The check after the overdraw: a deposit and a redemption | 0.30M |
| The check after the donation: a deposit that buys no shares, and a refused redemption | 0.25M |
| The least gas a claim succeeds with, given the vault harness's `CHECK_GAS` of 0.6M | 1.37M |
| A deposit in the guarded vault, which asks the tripwire | 0.20M |
| A redemption | 0.16M |

`a_claim_cannot_starve_the_check` searches for the least gas a claim succeeds
with. With one unit less, the tripwire refuses the claim before the check runs:
no gas a hunter picks gives the check less than its budget. A tripwire whose
terms give the check too little gas pays nobody, even for the donation.

No call's stack goes past 17 KiB of the guest's default 30. The tripwire's code
is 42 KiB of the chain's 64, the vault's 19, and the rest 11 or less.

## A claim

1. The hunter commits to
   `SHA-256(domain ‖ tripwire ‖ hunter ‖ exploit's code hash ‖ salt)`: see
   `commitment`.
2. In a later block, the hunter claims with the exploit's code hash and the
   salt, and attaches the exploit's code to the transaction. The tripwire:
   1. Checks the commitment is from an earlier block.
   2. Deploys a fresh copy of each of the system's contracts, the harness and
      the exploit, at addresses derived from the commitment, and gives each
      the terms' `sandbox_funds` in native tokens, from the hunter, for its own
      storage.
   3. Calls the harness's `setup`, then the exploit's `run`.
   4. Requires the check's gas and `RESERVE_GAS` to be left, and calls the
      harness's `holds` with exactly the check's gas.
   5. On `false`, records the breach and the copy it broke, and pays the
      hunter the bounty. On `true`, it refuses the claim with `Holds`, and on a
      check that throws, faults or runs out of gas, with `CheckFailed`. A
      refused claim reverts: nothing it deployed stays.

A contract asks `tripped()`. `wreck()` gives the broken copy's addresses, for
anyone to inspect.

## Writing a harness

The harness is the bounty's terms. What it checks is what the bounty pays for.

- **Take calls only from the tripwire that set it up.** The exploit runs
  between `setup` and `holds`, and can call anything, the harness included.
- **Give the attacker what any user could have.** The vault harness gives the
  attacker ten times the depositor's money, since borrowing for the length of
  a transaction costs little.
- **Return `false` only when the property fails.** A check that fails trips
  nothing, so the harness catches the failures that mean the property failed.
  The vault harness counts a redemption the vault refuses after taking the
  deposit as a loss, and a deposit the vault refuses as nothing taken.
- **Leave the copy unguarded.** The copy is not what the tripwire protects, and
  while the claim runs, the runtime would refuse the copy's calls to it.
- **Measure the check, and give it room.** `CHECK_GAS` is about twice the
  costlier check in the RV32 guest. Terms can give at most `MAX_CHECK_GAS`, so
  every claim fits in a transaction.

A bug in the harness is a bug in the bounty: if an exploit can make the
harness return `false` without breaking the system, the tripwire pays for that
too, and trips the breaker. The terms fix the harness's code hash, so hunters
can read the harness before they hunt, and the sponsor cannot change it.

## The vault and the donation

The vault prices a share at what it holds over the shares there are. What it
holds is its balance of the token, and anyone can send it tokens. The donation
exploit, on the copy the harness set up, with the 10,000 units it was given:

1. Deposits 1 unit in the empty vault, for 1 share.
2. Sends the vault its other 9,999 units directly. The vault holds 10,000, and
   its one share is worth all of it.
3. The harness deposits 1,000 units, for 1,000 × 1 / 10,000 shares: none. Its
   money belongs to the exploit's share.

Compound forks with an empty market lost money to this kind of bug: Hundred
Finance about $7 million in 2023, and Sonne Finance about $20 million in 2024.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| Copying a claim | Commit-reveal. A commitment names its hunter and must be from an earlier block, and the exploit's code reaches the chain with the claim. | `a_copied_claim_takes_nothing`, `a_claim_needs_a_commitment_from_an_earlier_block` |
| Blocking a claim | A claim writes no commitment, so re-committing a hunter's public commitment in the claim's block conflicts with nothing. | `a_copied_claim_takes_nothing` |
| Paying twice | The breach is written with `set_exclusive`: of two claims in one block, one lands. | `two_claims_in_one_block_conflict` |
| Starving the check | A claim needs the check's gas and `RESERVE_GAS` left after the exploit, or it is refused before the check, and the check gets exactly its gas. Only `false` trips. | `a_claim_cannot_starve_the_check`, `a_check_that_runs_out_of_gas_trips_nothing` |
| Tampering with the harness or the claim | Every claim deploys its own harness, which takes calls only from its tripwire. The runtime refuses reentrant calls. | `only_its_tripwire_calls_the_harness` |
| Leftovers of a failed claim | A refused claim reverts: no contract it deployed, and no exploit code, reaches the chain. | `an_exploit_that_breaks_nothing_trips_nothing` |
| A bounty pulled before a claim | A funder takes their part back only a notice after giving it, which hunters see, and adds nothing under notice. A withdrawal and a claim in one block each take from the pot as the block began: one lands. | `a_funder_takes_their_part_back_after_notice`, `a_withdrawal_and_a_claim_in_one_block_conflict` |
| Late bounties | Funding refuses a tripped tripwire. A bounty in the block of the trip lands after the claim read the pot, and `collect` pays it to the hunter. | `a_bounty_in_the_block_of_the_trip_goes_to_the_hunter` |
| A guard that guards nothing | The vault takes only a tripwire whose system includes its own code. | `a_vault_takes_only_a_guard_that_covers_its_code` |
| Storage griefing | A non-refundable item fee in native tokens for each item the tripwire stores: a pledge, a notice, a commitment, a breach and its wreck. The contracts a claim deploys pay for their own storage, from the hunter. | `callers_pay_for_what_they_store`, `the_largest_item_fits_the_fee` |
| Rigged terms | Terms are fixed when the tripwire starts, and checked: a harness, a check's gas no more than `MAX_CHECK_GAS`, a notice no longer than `MAX_NOTICE`. | `terms_are_checked` |

What it does not protect against:

- A claim held in the mempool shows the exploit to whoever sees it, before the
  vault stops. They can use it against the deployed vault in the claim's own
  block, which reads the tripwire as it began (see
  `a_deposit_in_the_block_of_the_trip_lands`). So can a producer.
- A hunter may still prefer to exploit the deployed contracts. The bounty must
  be worth more than what the bug can take: a tripwire makes the payment
  certain, not large.
- A claim is one transaction, on the state the harness sets up. A bug that
  needs other state, more transactions, or two transactions in one block is out
  of its reach.
- A harness that does not bound the calls it makes in its check can be made to
  run out of gas by an exploit that makes them costlier, and then trips
  nothing. The vault's costs do not grow with its state.
- The bounty's currency is trusted, as in any bounty.

## Try a change

1. Fix the bug. In the vault, keep what was deposited in a third `Balance`: add
   the amount to it in `deposit`, take the amount paid from it in `redeem`, and
   make `assets` return it. Run `cargo test -p tripwire --test test donation`:
   the claim fails with `Holds`. A donation no longer moves the price; it is
   lost to the vault.
2. Fix it halfway instead. In `deposit`, refuse a deposit that buys no shares:
   `ensure(shares > 0, VaultError::InvalidAmount);` before the transfer. The
   same test fails with `Holds`, since the harness's deposit is refused, and a
   refused deposit takes nothing. Now in `tripwire-donation`, send the vault 600
   instead of `stake - 1`. The harness's deposit buys one share, which redeems
   for 800 of its 1,000, and the claim pays again: the test fails only at its
   last check, of what the copy holds. A tripwire pays for its property, not for
   one exploit.
