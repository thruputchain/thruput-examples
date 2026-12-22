# Stable match: a residency match nobody runs

Every March, about 40,000 new doctors in the United States learn where they
will train. They rank the hospital programs they interviewed with; the programs
rank them; and one office, the National Resident Matching Program, runs an
algorithm over the lists that no one else sees. New York and Boston assign
pupils to public high schools the same way. The algorithm is **deferred
acceptance** (Gale and Shapley, 1962): applicants apply down their lists, and
each program holds on to the best applicants who have applied so far, without
accepting anyone until the end.

This contract runs that match on chain. The organizer decides who is in the
match, but not who goes where. Anyone can run the algorithm, and anyone can
check the result.

Read [Counter](../counter/README.md) and [Voting](../voting/README.md) first.

## Run

Complete the [setup](../../README.md#setup). From the repo root, without a
node or npm:

```sh
cargo test -p stable-match --locked --test test
```

Expected: **17 tests pass**, in about 20 seconds. The expected exceptions
appear in the output; the final result is what determines success.

To run the contract compiled to RV32, and print what its calls cost:

```sh
thruput test -p stable-match --no-capture
```

## How a match runs

A match has three phases, set by two deadlines when it starts:

1. **Sealing.** The organizer admits applicants, and admits programs with their
   number of positions. Each applicant ranks up to 12 programs, and each program
   ranks up to 48 applicants. Each participant hashes their list with a secret
   salt, and submits only the hash (the **seal**).
2. **Opening.** Each participant submits the list and salt that match their
   seal. An applicant's opening also sends their first application: a letter in
   their first choice's **mailbox**.
3. **Running.** Anyone may **crank** any program. A crank reads up to 16 letters
   from the program's mailbox. The program holds a seat for each applicant it
   ranks, while it has seats. When it is full, it keeps the applicants it ranks
   highest. Each applicant it turns down, or lets go, gets a letter in their
   next choice's mailbox. An applicant with no choices left is **unplaced**.

When no mailbox has mail, the match is **settled**. Each seat held is then
final, and the match is stable: no applicant and program both prefer each other
to what they got.

### An example

The `the_textbook_match` test has three applicants and three programs, with one
seat each:

| | First | Second | Third |
| --- | --- | --- | --- |
| Applicant 0 | Program 1 | Program 0 | Program 2 |
| Applicant 1 | Program 0 | Program 1 | Program 2 |
| Applicant 2 | Program 0 | Program 1 | Program 2 |
| Program 0 | Applicant 0 | Applicant 2 | Applicant 1 |
| Program 1 | Applicant 2 | Applicant 0 | Applicant 1 |
| Program 2 | Applicant 0 | Applicant 2 | Applicant 1 |

After the openings, program 0's mailbox holds letters from applicants 1 and 2,
and program 1's holds one from applicant 0. Crank the three programs in one
block:

1. Program 0 seats applicant 1, then lets them go for applicant 2, whom it ranks
   higher. Applicant 1's next letter goes to program 1.
2. Program 1 seats applicant 0, then turns down applicant 1. Applicant 1's next
   letter goes to program 2.
3. Program 2 seats applicant 1.

Applicant 0 goes to program 1, applicant 1 to program 2, and applicant 2 to
program 0. All three cranks commit in the same block.

## Read

1. [Implementation](src/implementation.rs): `StableMatch`'s doc comment, then
   `crank`. A crank reads the program's seats once, reads its mail, writes back
   the seats that changed, and only then posts letters for those it turned down.
2. [Tests](tests/test.rs): `any_crank_order_gives_the_same_stable_match` runs
   random matches four ways and compares them with a textbook implementation in
   [tests/common/mod.rs](tests/common/mod.rs).
3. [RV32 tests](tests/test_rv32.rs): the same harness on the compiled contract,
   at the sizes the contract allows.

## What Thruput adds

**Order does not matter, so anyone can crank, in parallel.** Deferred
acceptance gives the same match whatever order the applications are read in
(McVitie and Wilson, 1970). The contract therefore does not need a single
operator to run it. Anyone may crank any program at any time, and the
organizer cannot change the match by cranking, or by not cranking. The test
runs each random match four ways: every program in one block, in either order;
one program a block; and random subsets in random orders.

**Every program's crank can share a block.** A crank writes only its own
program's seats. It posts letters to other programs' mailboxes, which are
retrocausal queues: any number of transactions may add to one in a block, and
one may read from it. It also adds to `unsettled`, the count of applicants with
a letter in a mailbox, which is an `NNInt`: additions merge. So cranks of
different programs never conflict (`every_programs_crank_commits_in_one_block`).

**A chain of rejections can finish in one block.** A crank that runs after
another in the same block reads the letters the first one posted. In the
example above, applicant 1 moves through three programs in one block.

**Openings share a block too.** Each opening writes the applicant's own record,
posts one letter, and adds one to `unsettled`
(`openings_share_a_block_and_count_who_is_unsettled`).

## Incentives, attacks and limits

| Concern | Design | Test |
| --- | --- | --- |
| A program writes its ranking after reading the applicants' lists | Lists are sealed before any is opened. With applicants' lists in hand, a program can gain by ranking fewer applicants; sealed, it cannot know when that pays | `a_program_that_could_read_the_choices_would_cut_its_ranking` |
| An applicant lies about their preferences | Deferred acceptance is strategy-proof for applicants: no other list gets them a better program | `an_applicant_does_best_by_telling_the_truth` |
| Copying or guessing someone's seal | The seal covers the match's address, the participant's address and a 32-byte salt, so nobody else can open it, and a short list cannot be found by trying them all | `a_seal_opens_only_with_its_list_salt_and_owner`, `the_contract_seals_as_a_client_does` |
| One applicant applying twice | Opening writes the applicant's choice count exclusively, so two openings in one block conflict | `a_second_opening_in_the_same_block_does_not_commit` |
| Two cranks of one program in a block | Only one transaction a block may read from a mailbox; the other does not commit | `a_second_crank_of_a_program_in_its_block_does_not_commit` |
| A cranker that holds a program back | A crank reads a full batch (`CRANK_BATCH`, 16), or every letter there is. It cannot read just one | `a_crank_reads_one_batch_at_most` |
| A cranker that steers the result | Mailboxes are first in, first out, and the order of reading does not change the match | `any_crank_order_gives_the_same_stable_match` |
| Crank gas | Bounded by the batch, whatever the size of the match. Each applicant sends at most one letter to each program, so a match needs at most as many letter reads as there are choices in all lists | `guest_costs` |
| A program that never opens its ranking | Its cranks turn everyone down, and its applicants move on | `a_program_that_never_opens_turns_everyone_down` |
| Storage | Only admitted participants write, and each a bounded amount: an applicant up to 12 choices, a program up to 48 ranks and 8 seats, and one letter in a mailbox per applicant at a time. The contract pays for storage from its native-token balance, which the organizer funds, so the organizer knows the cost when it admits | |

On RV32 (`thruput test -p stable-match --no-capture`):

| Call | Gas |
| --- | ---: |
| `open_ranking`, 48 applicants | 2.03M |
| `open_choices`, 12 programs | 0.67M |
| `crank`, 16 letters, each displacing someone who applies on | 2.49M |
| `crank`, 16 letters, filling 8 seats and displacing 8 | 1.54M |
| `crank`, an empty mailbox | 0.20M |

What the contract does not protect against:

- **Lists become public when opened.** The NRMP keeps rank lists confidential.
  Here, once the lists are opened, anyone can read who ranked whom.
- **Withdrawing after sealing.** A participant can still decide not to open,
  after reading the lists that others have opened. That removes only them from
  the match. Someone who runs two programs, however, could withhold one to send
  its applicants to the other.
- **Guessing.** No stable matching mechanism is strategy-proof for both sides
  (Roth, 1982). A program can still rank fewer applicants and hope. Sealing
  takes away the information that would make that safe.
- **The organizer's choice of who takes part.** The organizer can leave someone
  out, or admit fake applicants. A fake applicant matters only if a program
  ranks them.
- **Nobody is paid to crank.** The organizer, or any participant who wants the
  result, pays the gas. Not cranking can delay the result, but not change it.
- **A last-minute opening.** A block producer can leave an opening out of the
  last block of the window. Open early.
- **Couples.** The NRMP lets two doctors match as a pair. With couples, a stable
  match may not exist, and this contract does not support them.

## Try a change

1. **First come, first served.** In `crank`, make a full program turn everyone
   down: change `if rank < held[lowest].rank` to `if false`. Run
   `cargo test -p stable-match --locked --test test any_crank`. The match now
   depends on who applied first, and differs from deferred acceptance's, which
   is the stable one. Holding seats until a better applicant arrives is what
   makes the order irrelevant.
2. **Apply twice.** In `open_choices`, write the choice count with `set`
   instead of `set_exclusive`. Run
   `cargo test -p stable-match --locked --test test a_second_opening`. Both
   openings now commit, because two identical writes do not conflict: the
   applicant has two letters in the mail and could hold two seats.

To run your own match, deploy the contract and call `initialize` with the
organizer and the two deadlines. The organizer calls `admit_program` and
`admit_applicant`. Participants compute their seal off chain, as
`client_seal` does in [the tests](tests/common/mod.rs), call `seal_ranking` or
`seal_choices`, and then `open_ranking` or `open_choices` once sealing ends.
After opening ends, call `crank` on each program for which `has_mail` is true,
until `settled` returns true. Then `seats` gives each program's matches.
