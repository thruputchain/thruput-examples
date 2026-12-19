# Secret Santa: a draw nobody runs

In a Secret Santa, everyone draws a name and buys that person a gift, and nobody
knows who drew them. Someone has to run the draw. Names drawn from a hat need a
room. An organizer who draws them on a computer learns every pair, and an app
that does it learns them instead.

This draw has no one running it. An organizer names the invitees and leaves.
Each member who joins learns whom they give to, and nothing else. The organizer
learns nothing, and neither does the chain.

The draw is an anonymous broadcast. Each member makes up a *pseudonym* (a fresh
public key) and the members publish their pseudonyms together. Everyone sees the
list, and nobody can tell who put which pseudonym on it. Sorted, the list is a
circle: each pseudonym gives to the next, and the last gives to the first. So
nobody draws themselves, and nobody's Santa is also their recipient. A member
finds their own place on the circle, and so their recipient's pseudonym. To learn
who that is, each member writes a sealed letter to every place on the circle.
Only the letter to their own Santa's place is real, and only that Santa can open
it.

What makes it a Thruput example:

- **A round in one block.** In each round, every member posts values that the
  contract adds into sums. The additions go into counters that transactions only
  increase, so they merge. All sixteen members of a full draw can post in the
  same block, and no post has to wait for another.
- **Members post from their own accounts.** Anonymity on a chain usually needs
  a relayer, so the sender's account cannot give the sender away. Here every
  member posts openly, and the arithmetic hides who sent which pseudonym.
- **The cheater can be found.** A member who posts garbage spoils the round for
  everyone. The other members then reveal their secrets. The contract
  recomputes each member's masks, 15 Diffie–Hellman exchanges and 480 pad
  hashes for a full draw, and finds whose post does not open, in one call of
  3.4 million gas.

Read [Counter](../counter/README.md), [Waitlist](../waitlist/README.md) and
[Commitments](../commitments/README.md) first.

## Read in this order

| File | Crate | What it does |
| --- | --- | --- |
| [`dcnet/src/lib.rs`](dcnet/src/lib.rs) | `dcnet` | The anonymous broadcast: pads that cancel, power sums, and solving them. Pure, and usable off chain. |
| [`santa/src/implementation.rs`](santa/src/implementation.rs) | `secret-santa` | The contract: seats and bonds, the rounds, checking a solution, finding a cheater, and letters. |
| [`santa/tests/common/mod.rs`](santa/tests/common/mod.rs) | | A member's wallet: keys, posts, and letters, made off chain. |
| [`santa/tests/test.rs`](santa/tests/test.rs) | | A draw from start to finish, and the ways a run fails and recovers. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p dcnet --locked
cargo test -p secret-santa --locked --test test
```

Expected: **2 tests pass**, then **12 tests pass**. In the first test five
friends draw names. Each phase's posts land in one block, anyone solves the
sums, and every friend accepts the circle. Each friend then opens the letters
to their place. Exactly one is real, from the friend they give to, and the
gifts go once round the circle. Other tests show a second post by one member in
one block failing, and a member who never mixes being dropped. They show a
jammer, two colluders, a forged circle, copied keys, a copied commitment, and a
member who refuses a fair circle, each being found. They also cover calling off
draws that are too small, and refusing a bad setup. Expected exceptions appear
in the output. The final result decides success.

To measure the contract as it runs on chain, with sixteen members, the most a
draw allows:

```sh
thruput test -p secret-santa --show-output
```

## How a draw goes

The organizer deploys the contract and calls `initialize` in the same
transaction, with the invitees, a bond, and a window of time. Invitees `join`
within the window, and pay the bond. Then the first *run* starts. Each phase of
a run lasts one window, and some end early.

| Phase | Who | What |
| --- | --- | --- |
| Keying | each member | `post_keys`: a fresh exchange key for this run, and a commitment to a fresh pseudonym. Ends early once everyone has posted. |
| Mixing | each member | `mix`: the powers of their pseudonym, masked. Ends early once everyone has mixed. |
| Decoding | anyone | `decode`: the pseudonyms the sums solve to. The contract checks them against the sums. |
| Accepting | each member | `accept`: once the member has found their own pseudonym on the circle. When everyone has accepted, the draw is made. |
| Drawn | each member | `send_letters`, then `withdraw` the bond. |

The sums alone cannot be trusted. The last member to mix sees the total of
everyone else's posts. They could post whatever makes the sums solve to a
circle of their own choosing, so the circle counts only once every member has
found themselves on it.

A run can fail in three ways. Each time the run starts again without whoever
failed it:

- **A member never mixes.** The masks cancel only when every member has
  mixed. Once the window closes, anyone may `restart`. Members who posted keys
  and did not mix are ejected, and lose their bonds.
- **A member jams.** The sums then solve to nothing, and nobody can decode
  them. (About one time in `n!` they solve to made-up pseudonyms, and nobody
  accepts those: see the next case.) When the decoding window closes, each
  member must `reveal` their exchange secret, pseudonym and salt. The contract
  checks each member's post against them, and a jammer's post does not open.
  After the window, `restart` ejects whoever did not reveal. Revealing unmasks
  the run, so a revealed run is never drawn, and members make new secrets for
  the next run.
- **Not everyone accepts the circle.** When the accepting window closes, the
  run is revealed in the same way. A forged circle is found because the
  forger's post does not open. If every post opens, the circle held every
  member's pseudonym. In that case `restart` ejects whoever did not accept it.

Some draws are called off. A run of fewer than four members is too small:
with three, a member who learns whom they give to knows who gives to them, the
one left. A draw is called off when a run's keys close with fewer than four
members, when ejections leave fewer than four, or after eight runs. When a draw
is called off, members `withdraw` their bonds.

## How the pseudonyms stay unlinked

This is a DC-net ("dining cryptographers network"). It uses power sums, as
[DiceMix](https://eprint.iacr.org/2016/824) does. Every pair of members shares a
secret: the Diffie–Hellman secret of their two exchange keys. From it, the pair
derives a random *pad* for each slot. One member of the pair adds the pad to
their post and the other subtracts it. A member's post therefore looks random
to anyone who lacks their secrets. When the contract adds every post up, the
pads cancel.

What survives the cancelling is the messages. Member `i` puts its pseudonym
`m_i`, read as a number, to the `k`-th power in slot `k`. So the sums are the
power sums `m_1^k + ... + m_n^k`, for `k` from 1 to `n`. They do not say who
sent what, but they fix the set of pseudonyms. Newton's identities turn the sums
into a polynomial whose roots are the pseudonyms, and
[`dcnet::solve`](dcnet/src/lib.rs) finds the roots off chain. The contract only
checks the answer: it computes the power sums of the posted pseudonyms and
compares them, which is cheap.

The numbers are Ristretto255 scalars, 253 bits each. A contract counter holds
127 bits, so each value is split into three 96-bit limbs. Each limb goes in its
own counter, and the counters merge. A pseudonym is a Ristretto255 public key
whose 32-byte encoding is also a scalar. About one key in five has such an
encoding, so a wallet tries keys until it finds one.

Each letter is a one-time Diffie–Hellman exchange with the pseudonym at the
place it goes to. A decoy and a real letter are the same size and look alike.
The real letter carries a signature by the sender's pseudonym. Only the member
whose place comes next can make that signature, so a Santa can tell their
recipient's letter from a forgery.

## Fees, limits and incentives

- **Each call is bounded.** A draw has at most 16 members. A post holds one
  value for each member, so revealing a member recomputes masks for 15
  partners. On RV32, with 16 members:

  | Call | Gas |
  | --- | --- |
  | `post_keys` | 251 thousand |
  | `mix` | 468 thousand |
  | `accept` | 247 thousand |
  | `send_letters` | 358 thousand |
  | `reveal` | 3.4 million |
  | `decode` | 3.8 million |

  Each caller pays for their own call. Anyone may decode, and every member
  wants the draw made.
- **A run that fails costs whoever failed it.** Each restart ejects the members
  who held the run up, and they lose their bonds. A forfeited bond stays in the
  contract. Paying it to anyone would pay them to see a run fail.
- **Copying another pseudonym does not pay.** Two colluders who post the same
  pseudonym jam the run with posts that are each well formed. When the run is
  revealed, a pseudonym can be claimed only once, so one of the two is ejected.
  Copying an honest member's pseudonym fails too: the copier would have to post
  powers of a pseudonym other than the one they committed to, and their reveal
  would not open.
- **Copying another member's keys does not pay.** A commitment is bound to
  the draw, the run and its member's account, so a copied one never opens: a
  copier cannot wait for its owner's reveal and race to claim the pseudonym.
  A copied exchange key is no use for making pads either. A wallet finds its
  seat by its account, not by its key, so a copy cannot make an honest member
  post as the wrong seat.
- **Forging the circle does not pay.** A circle that leaves out an honest
  member's pseudonym is never accepted. When the run is revealed, the forger's
  post does not open, and the forger is ejected.
- **Refusing a fair circle does not pay.** Refusing stops the draw, but when
  the run is revealed every post opens. The refuser is then ejected.
- **Undecoded runs are limited.** If everyone is honest and nobody decodes, the
  run is revealed and restarts with nobody ejected. A draw is called off after
  eight runs, and members get their bonds back.
- **Bonds come back with the letters.** A member in the draw withdraws only
  after posting their letters, so a wallet sends them before it takes the bond
  back. The contract cannot tell a real letter from a decoy, which is the point
  of them, so it cannot check that one was real. A member who sends only
  decoys still gets their bond back, but nobody else loses by it. Their Santa
  cannot tell who they are, so they get no gift.

## What it does not hide

- Who was invited, who joined, and who posted in each phase are all public.
  Only who gives to whom is hidden.
- Everyone but one member, together, can tell that member's place by
  elimination. That is true of any draw.
- Members who compare notes learn more than in a draw from a hat. A Santa
  learns their recipient's place on the circle as well as their name. If the
  member two places on is in on it too, the two of them know the member
  between them: whom that member gives to, and who gives to them.
- Friends who agree to give to each other can pick neighboring pseudonyms. That
  is no more than two friends swapping names after any draw. The last member to
  mix can compute the other members' pseudonyms a block early, and post the
  powers of a different pseudonym of their own. That member chooses their own
  place on the circle, and everyone still accepts it. They cannot change anyone
  else's place, or learn who stands there.
- A Santa learns whom they give to, by design. The recipient learns nothing
  about their Santa.
- This is a teaching example. Its cryptography has not been audited.

## Try a change

In [`santa/tests/common/mod.rs`](santa/tests/common/mod.rs), find
`adds: seat < member.seat` in `post`, and change it to `adds: true`. Every
member now adds every pad, and nobody subtracts one. Predict the result, then
run:

```sh
cargo test -p secret-santa --locked --test test everyone_learns
```

The test fails at `the sums solve`. The pads no longer cancel, and what is left
is the power sums plus noise. No set of pseudonyms has those sums. This is what
a jammer's post looks like to everyone else. Change it back.
