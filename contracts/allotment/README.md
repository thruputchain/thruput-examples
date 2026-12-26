# Allotment: a package auction the chain solves

A seller offers up to ten lots: plots in a community garden, stalls at a
market, hours on a festival stage. Bidders often want lots together or not at
all: two stalls side by side, or a stage's Saturday afternoon and evening. Sold
one at a time, a bidder who needs both must bid on each without knowing whether
they will get the other, and may be left holding one they cannot use.

Here a bid names a **bundle** of lots and what the whole bundle is worth, and
wins all of it or nothing. Bids are sealed, then revealed. Then the contract
finds the way of selling the lots that is worth the most, and charges each
winner the harm its win does to everyone else: the **Vickrey–Clarke–Groves
(VCG)** price. Under VCG, no bidder can do better than to bid what a bundle is
really worth to them, whatever the others bid.

What makes it a Thruput example:

- **An exact combinatorial solve in one transaction.** Finding the best
  packing of bundles is NP-hard. With ten lots, the contract solves it exactly,
  over a table of all 1,024 sets of lots. VCG then solves again once for each
  winner, without it. The costliest auction, 128 bids and ten winners, is
  eleven solves: 73 million gas in the RV32 guest, 7% of the billion a
  transaction may use. Where computation is scarce, package auctions are
  solved off the chain, and the chain is asked to trust the result or to check
  a proposed one.
- **A crowd seals in one block, and reveals in another.** A bid lives in a
  seat the bidder picks, so sealing and revealing write only the bidder's own
  seat. The count of seats only adds, and additions merge. In the tests, 64
  bidders seal in one block and reveal in the next.
- **The order cannot matter.** Who wins and what they pay depends on the
  revealed bids and their seats, never on the order they arrived in. When two
  packings tie, the lower seat wins, and the tests show that no tie-break
  changes anybody's payoff.
- **Equal writes merge, so some calls take a lock.** A seal, the close and a
  claim each take an exclusive lock, because sending one twice in a block would
  otherwise take a deposit twice, pay the seller twice, or refund a seat twice.
  A reveal takes none: two reveals of one seat write the same bid, and nothing
  else.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/solve.rs`](src/solve.rs) | Who wins and what they pay: the table over sets of lots, and VCG prices. Pure: a client computes the same outcome off the chain. |
| [`src/implementation.rs`](src/implementation.rs) | The auction: seats, sealing, revealing, the close, and claims. |
| [`tests/solve.rs`](tests/solve.rs) | The solver against brute force, and VCG's properties and weaknesses. |
| [`tests/test.rs`](tests/test.rs) | The auction, including the same-block cases. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p allotment --locked
```

Expected: **27 tests pass**, and 1 RV32 test is ignored.

[`tests/solve.rs`](tests/solve.rs) (9) checks the solver on thousands of
random small auctions against trying every set of bids. It finds the best
packing, and the best for every set of lots. Each price is the harm its winner
does, at most its bid and at least its bundle's reserves. No bidder ever gains
by bidding other than its value. Every best packing gives everybody the same
payoff. Then it shows VCG at work on small cases: a pair sells as a pair, and
two classic weaknesses, below.

[`tests/test.rs`](tests/test.rs) (18) runs the auction. Three stalls sell as a
pair and a single, at VCG prices, and every token paid in is paid out. The
close finds what the solver finds. While bids are being revealed, the outcome
shows how the auction would come out so far. 64 bidders seal in one block and
reveal in another. The same bids revealed in opposite orders close alike. A
seal sent twice in one block lands once; so do two closes and two claims.
Revealing twice is harmless. A bond not revealed goes to the bids that were.
A reveal must open its own seal, in time, and be covered by its deposit.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p allotment
thruput test -p allotment
```

It runs the costliest auctions in the RV32 guest: ten lots, 128 seats, every
bid revealed, and every lot won by a bid on it alone, so the close solves eleven
times. In one, the 118 losing bids are bundles of two to five lots. In the
other, they are all on lot 0 alone. A bid on one lot fits half of all sets of
lots, the most a bid can, so the solver weighs each of them most often:

| Call | Mixed bundles | All on lot 0 |
| --- | ---: | ---: |
| A seal | 0.13M | 0.13M |
| A reveal | 0.12M | 0.12M |
| The close | 29.2M | 73.4M |
| A claim | 0.21M | 0.21M |

`CLOSE_GAS` is 160 million, and the test checks that it is at least twice what
either close took. The deepest stack a call reaches is 7 KiB of the
guest's 30, and the solver's table takes 16 KiB of its heap.

## How it works

**Sealing.** A bidder picks a free seat, pays a deposit, and posts a
[`commitment`](src/implementation.rs): the SHA-256 of the auction, the seat,
the bidder, the bid and a random salt. The deposit covers a **fee**, which
the seller keeps, and a **bond**, which comes back when the bid is revealed. It
also backs the bid: a bid may be worth at most the deposit less the fee.

**Revealing.** Once sealing ends, anyone who knows the salt reveals the bid.
The contract checks that it opens the seat's commitment.

**The close.** Once revealing ends, anyone closes. The close reads every
revealed bid and fills a table: for each set of lots, the most it can be worth.
The best use of a set either keeps its lowest lot, at the lot's reserve, or
sells it with a bid that holds it and fits in the set. What is left is a
smaller set, already in the table. The table's last entry is the best welfare:
the winning bids plus the reserves of the lots left unsold.

Each winner `i` pays what the others would have had without it, less what they
have now:

```text
price_i = best_without_i - (welfare - value_i)
```

A price depends on whether its winner wins, not on what it bid, so no bidder
does better than to bid its true value. A price is never more than its bid, and
never less than the reserves of its bundle: without the winner, the others
could always leave those lots unsold. When packings tie for the best, the close
sells rather than keeps, and takes the lowest seat. A winner that is not in
every best packing pays exactly its bid, and every other winner's price is the
same in each, so the choice changes nobody's payoff.

**Claims.** Each seat then claims what is left of its deposit: less the fee,
less its price if it won, plus its share of the bonds of seats never revealed.
A seat never revealed loses its bond. Anyone may claim for anyone; the refund
goes to the bidder. `holder(lot)` names who won each lot, for the seller or
another contract to act on.

## Incentives, abuse and limits

| Concern | Design | Test |
| --- | --- | --- |
| A bidder bidding low to pay less | A VCG price does not depend on its winner's bid, only on whether it wins | `no_bid_beats_the_truth` |
| The seller, or anyone, bidding against bids they can see | Bids are sealed until sealing ends, and bound to their seat and bidder | `a_reveal_must_open_its_seal`, `a_copied_seal_cannot_be_revealed` |
| Sealing several bids, then revealing whichever suits | A bid not revealed loses its bond, to the bids that were revealed: not to the seller, who might have sealed it | `bonds_not_revealed_go_to_those_who_reveal` |
| Taking every seat to keep bidders out | Every seat pays the fee, revealed or not. Set it so that buying every seat costs more than spoiling the sale is worth | `with_no_reveals_nothing_sells` |
| A bid its deposit cannot pay | A bid is worth at most the deposit less the fee, and a price is at most its bid | `deposits_back_their_bids` |
| A seal, close or claim sent twice in a block | Exclusive locks | `a_retried_seal_lands_once`, `two_closes_in_one_block_pay_once`, `a_seat_is_claimed_once` |
| The block proposer's order | The outcome depends on bids and seats alone, and ties change no payoff | `the_order_of_the_reveals_does_not_matter`, `ties_change_nobodys_payoff` |
| Unbounded work | At most 10 lots and 128 seats, so the costliest close is the one the guest test runs; seals, reveals and claims do constant work | `guest_the_costliest_auctions` |
| Storage | Bidders create at most two items a seat, and the seats are bounded, so the seller funds them all up front. Claims delete them | |

What it does not protect against:

- **False names.** VCG cannot tell one bidder from two. In
  `false_names_pay_less`, a bidder who wants both lots at 10 pays 8 as
  itself, but nothing as two names that each want one lot. A seat is an
  address, and addresses are free.
- **Low revenue.** In `the_threshold_problem`, two bidders win a lot each
  at 10 and pay nothing, though a third offered 10 for the pair. Each alone
  does the others no harm.
- **Reserves are the seller's floor against both.** No lot sells below its
  reserve, whatever the bids.
- **Bid rings.** Bidders who agree among themselves to bid low can win cheap,
  as in any auction.
- **One bundle a seat.** A bidder who would take either of two bundles needs
  two seats, and may win both.
- **What deposits show.** Everyone sees a deposit, which bounds its bid. A
  bidder who would rather not show how high they might go deposits more.
- **Seats are first come, first served.** Once they are taken, later bidders
  are shut out until the next auction.
- **Delivery.** The contract records who won what. The lots themselves, and
  whether the seller hands them over, are outside it.

## Try a change

In `seal`, in [`src/implementation.rs`](src/implementation.rs), change
`set_exclusive` to `set`, and rerun `a_retried_seal_lands_once`. Both seals now
commit: they write the same seat with the same value, and equal writes merge.
The bidder pays the deposit twice, and the seat counts twice.

Next: [Prediction markets](../prediction-market/README.md) for another
mechanism that discovers prices on chain, or [Waitlist](../waitlist/README.md)
for a fee that concurrent callers share.
