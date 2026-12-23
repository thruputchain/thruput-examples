# Letterbox: tokens sent to an email address, spent by email

Everyone you might pay already has an email address, and almost nobody has a
wallet. A letterbox lets you pay the address. Its owner spends what arrives by
sending email: no keys to keep, no app to install, and no gas to buy.

Anyone deposits tokens to an address: `deposit("bob@example.org", 25)`. To spend
them, Bob writes to the letterbox's inbox, with a command as the subject:

```text
From: Bob <bob@example.org>
To: Letterbox <letters@letterbox.example>
Subject: send 10 to carol@example.net
```

or `withdraw 10 to <a base58 address>` to move them onto the chain. Anyone
delivers the letter: they call `deliver` with its header fields, and are paid
the postage from Bob's mailbox. A relayer that reads the inbox does this for
everyone, but nobody has to trust it: it cannot change a letter or spend from a
mailbox without one, and Bob can deliver his own.

What makes the letter Bob's word is a signature he never sees. Bob's mail
provider signs every message it sends with **DKIM** (RFC 6376): an RSA signature
over the `From`, `To`, `Subject` and other fields, with a key it publishes in
DNS for its domain. Receiving mail servers check it to catch forged mail. The
letterbox checks it too, in contract code, and so knows example.org's servers
sent this subject from bob@example.org.

What makes it a Thruput example:

- **The whole DKIM check runs in the contract.** Parsing the header fields,
  putting them in their signed form, SHA-256, and a 2048-bit RSA check: 3.1
  million gas in the RV32 guest. Projects that bring email to other chains,
  such as zk-email, check DKIM in a zero-knowledge proof made off the chain,
  for privacy and because their virtual machines make RSA arithmetic and string
  handling expensive. Here the letter itself is the proof.
- **Payments to one address merge.** A mailbox is a `Balance`. Deposits and
  `send`s add to it, and additions merge, so thirty friends pay Alice in one
  block, and letters from ten senders to Bob land with a deposit to him in that
  same block.
- **A mailbox cannot be overdrawn, even by letters in one block.** A letter
  checks its sender's balance as the block began, and debits it. The runtime
  takes debits from one balance together in a block only while their sum fits,
  so three letters from Alice that each fit land together, and a fourth that
  would overdraw her is left out of the block.
- **A letter delivers once.** Its mark is written with `set_exclusive`, so of
  two deliveries of one letter in one block, one lands.

Read [Counter](../counter/README.md), [ERC20](../erc20/README.md) and
[Airdrop](../airdrop/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/rsa.rs`](src/rsa.rs) | RSA with PKCS #1 v1.5 padding and SHA-256, in Montgomery arithmetic on 32-bit limbs. Pure, and usable off the chain. |
| [`src/dkim.rs`](src/dkim.rs) | Reads a letter: the header fields, the signature's tags, and the signed form of the fields it names (relaxed canonicalization). Needs no host call. |
| [`src/command.rs`](src/command.rs) | Email addresses, and the commands a subject may hold. |
| [`src/implementation.rs`](src/implementation.rs) | The contract: keys, mailboxes, deposits and deliveries. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p letterbox --locked
```

Expected: **35 tests pass**, and 1 RV32 test is ignored.

[`tests/dkim.rs`](tests/dkim.rs) (15) reads letters off the chain. Every letter
in [`tests/fixtures`](tests/fixtures) was signed by
[dkimpy](https://launchpad.net/dkimpy), a DKIM implementation apart from this
one, and checked by its verifier; each verifies here. RSA signatures with
PKCS #1 v1.5 are deterministic, so signing those letters again here gives
dkimpy's signatures to the byte: that checks the canonicalization and the
arithmetic that the other tests sign their own letters with. Changing a signed
byte breaks the signature; adding an unsigned field, or white space, does not.
A letter with a second `Subject` above the signed one is refused. So are broken
letters, each for its reason, and letters past the caps on fields and tags.

[`tests/test.rs`](tests/test.rs) (20) runs the contract. Alice sends to Bob and
withdraws by email, and the relayer is paid. A letter delivers once, even when
signed twice. Only an address's own domain signs for it, only a command to the
inbox is carried out, and a reply or an automatic reply that quotes a command
does nothing. A letter keeps for a day. Thirty deposits to one address land in
one block, and so do ten senders' letters to one payee. Three letters from one
mailbox share a block, and a fourth that would overdraw it is left out. A false
key gives a domain's mailboxes two days to leave, and a revoked key signs for
nothing. Under priced storage, callers pay for what they store.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifacts the guest test loads, and run
it:

```sh
thruput build -p erc20 -- -F metadata
thruput build -p letterbox
thruput test -p letterbox --no-capture
```

It runs, in the RV32 guest:

| Call | Gas |
| --- | ---: |
| `propose_key`, 2048 bits | 1.69M |
| `deposit` | 0.14M |
| `deliver`, a `send` signed with a 2048-bit key | 3.11M |
| `deliver`, a `withdraw` signed with a 2048-bit key | 3.11M |
| `deliver`, a `send` signed with a 1024-bit key | 1.03M |
| `deliver`, the largest letter: 4,096 bytes, 64 fields, 32 tags, 64 signed names | 3.46M |

Nearly all of a delivery is 19 Montgomery products: seventeen to raise the
signature to 65537, and two to move into and out of Montgomery's form. The
constant `R² mod n` those need takes eleven more, so `propose_key` finds it
once and stores it with the key. No call's stack goes past 7 KiB.

The contract is compiled for size (`opt-level = "s"` in the workspace
`Cargo.toml`), to stay well under the chain's 64 KiB cap on code.

## A letter

A letter is the header fields of an email, each ending in CRLF, as an email
client's "show original" gives them. A client keeps the fields the signature
names and the signature, and drops the rest, such as the `Received` lines added
on the way. The body is not sent: what the letter says is in its subject.

`deliver` refuses a letter, with a reason, unless:

| Check | Why |
| --- | --- |
| It has a `DKIM-Signature`, version 1, `rsa-sha256`, with relaxed header canonicalization, and `t=` | The algorithm large providers use. `t=` says when it was signed. |
| `From`, `To`, `Subject` and `Message-ID` each appear once, and the signature names them | The contract reads the instance that was signed: a second `Subject` above it, which a reader taking the first would see, is refused. |
| It was signed within a day of the block (the terms' `max_age`), and at most 15 minutes after it, and its `x=` has not passed | A letter held back cannot be delivered when it suits the relayer. |
| `From` names one address, and its domain is the signing domain, `d=` | Only example.org's servers speak for bob@example.org. A provider that relays mail signs as itself, not as its senders. A list such as `Mallory <mallory@…>, <alice@…>` is refused, in case a provider checks only the first. |
| `To` is the letterbox's inbox | A reply quoting a command carries nothing out. Each letterbox needs an inbox of its own, or a letter to one would deliver at the other too. |
| The subject is exactly a command | `Re: send 10 to …` and `Automatic reply: …` are not. |
| The sender's mailbox and the `Message-ID` make a letter not delivered before | A provider names each message it sends once. Two signatures on one message make one letter. |
| A key is registered for `d=` and `s=`, and its delay has passed | |
| The signature is the key's | Last, since it costs the most. |

The checks before the signature are cheap, so a relayer learns of most mistakes
for little gas. Then the letter's mark is written, the sender's mailbox pays
the amount and the postage, and the command runs.

A command is words separated by spaces. `send`, `withdraw` and `to` may be in
any case, since phones capitalize the first word:

| Subject | What it does |
| --- | --- |
| `send <amount> to <email address>` | Moves `amount` to the address's mailbox. |
| `withdraw <amount> to <base58 address>` | Pays `amount` of the currency to an account on the chain. Wallets show addresses in base58. |

Amounts are whole units of the currency. An address's mailbox is the SHA-256 of
`MAILBOX_DOMAIN` and the address in lowercase.

## Keys

The chain cannot read DNS, so a **registrar** says which key each domain
publishes: `propose_key(domain, selector, modulus)`, with the modulus from the
`p=` of the TXT record at `<selector>._domainkey.<domain>`. A key of 1024 to
2048 bits; RFC 8301 puts the floor at 1024, and large providers use 2048.

The registrar is trusted. A false key for example.org would let its holder
write letters from any example.org address. So a proposed key signs for
nothing for the terms' `key_delay`, two days in the tests: everyone sees the
`KeyProposed` event, and an example.org mailbox has that long to move its money
out with a letter its real key signs (`a_false_key_gives_mailboxes_time_to_leave`).
`revoke_key` takes effect at once: for a key a domain retires, and above all
for one whose private half is out. Cryptographers have urged providers to
publish their retired DKIM keys, so that old mail can be denied; anyone could
forge letters with such a key.

In production the registrar would be a multisig or a committee that reads DNS,
and would watch for each domain's keys to rotate.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A relayer changes a letter | Every field the contract reads is signed. Changing a byte breaks the signature. | `a_changed_letter_delivers_nothing`, `a_changed_letter_does_not_verify` |
| A relayer redirects a withdrawal or a send | The payee is in the signed subject. The relayer gets the postage and nothing else. | `alice_withdraws_by_email` |
| Delivering a letter twice | Its mark, from the sender's mailbox and `Message-ID`, is written with `set_exclusive`. A second signature on one message makes the same mark. | `a_letter_delivers_once`, `a_second_signature_on_one_message_delivers_nothing` |
| Somebody else's domain, or a subdomain, signs for an address | The `From` domain must be `d=`, exactly. | `only_an_addresss_own_domain_signs_for_it` |
| A reply, an automatic reply, or a letter to another letterbox | The subject must be exactly a command, and `To` the inbox. | `only_a_command_to_the_inbox_is_carried_out` |
| A fake field above a signed one | Each field read must appear once, and be signed. | `each_field_a_letter_is_read_for_is_there_once_and_signed` |
| A display name that looks like an address, or a list of addresses | The address is in the last angle brackets, and the name before them, outside quotes, may not start another. | `a_from_field_names_one_address`, `only_an_addresss_own_domain_signs_for_it` |
| A letter held back | It keeps for the terms' `max_age` after it was signed, and not past its own `x=`. | `a_letter_keeps_for_a_day` |
| Overdrawing a mailbox with letters in one block | Each letter checks the balance the block began with, and the runtime keeps a block's debits within it. | `letters_from_one_mailbox_share_a_block_while_it_holds_enough` |
| A false key | It waits `key_delay` before it signs, while mailboxes leave. | `a_false_key_gives_mailboxes_time_to_leave` |
| A published or retired key | `revoke_key` removes it at once. | `a_revoked_key_signs_nothing` |
| Paying a relayer | The postage, from the sender's mailbox, only for a letter that delivers. Relayers simulate first, and a letter that fails costs only its relayer's gas. | `alice_sends_by_email` |
| Heavy letters | At most 4,096 bytes, 64 fields, 32 tags and 64 signed names, and keys of at most 2048 bits. Cheap checks come before the RSA check. `DELIVER_GAS` is about twice the costliest measured. | `a_letter_has_bounded_parts`, RV32 test |
| One signature, two encodings | A signature is a number below the modulus, in as many bytes; its base64 has one encoding. | `a_signature_has_one_encoding` |
| Storage griefing | A non-refundable item fee in native tokens for each item stored: a deposit pays for a mailbox, a letter for its mark and for the mailbox a `send` pays into. `item_fee_needed` sizes it, and a test pins the size. The founder pays for the terms and the keys. | `callers_pay_for_what_they_store`, `the_item_fee_covers_a_letters_mark` |

What it does not protect against:

- **Privacy.** A letter is public once delivered: its sender's address, its
  payee and the amount. So is a deposit. A zero-knowledge proof of the same
  checks would hide them. Checking DKIM directly on chain saves the proving
  step, at the cost of that privacy.
- **The provider.** Bob's mail provider can sign anything as Bob, and so can
  anyone who takes over his email account. A mailbox is as safe as the email
  account, and should hold what one would keep in a payment app.
- **The registrar**, as above, for liveness: by revoking every key, it can
  freeze mailboxes. The delay protects their funds from a false key, not from a
  missing one.
- **Mistyped addresses.** A deposit or a `send` to an address nobody reads
  stays there. Nothing is refunded.
- **Local parts.** Addresses are compared in lowercase. `bob.smith` and
  `bobsmith` are different mailboxes, even where a provider delivers both to
  one person.
- **Providers that do not fit.** Signatures without `t=`, with `simple` header
  canonicalization, with Ed25519 (RFC 8463), or with keys over 2048 bits are
  refused. Each would be a small addition.
- **Censorship.** The inbox's relayer may not deliver a letter. Bob can copy
  himself on it and deliver his copy, or anyone may.

## The fixtures

[`tests/fixtures/sign.py`](tests/fixtures/sign.py) made the keys and letters:
two throwaway RSA keys, of 2048 and 1024 bits, for example.com and example.org,
and four letters dkimpy signed with them, at 2027-01-15T08:00:00Z. The tests
sign more letters with the same keys. To make new ones, with dkimpy and OpenSSL:

```sh
cd contracts/letterbox/tests/fixtures
python3 sign.py
```

## Try a change

1. In `Letterbox::check`, pass `&letter.signature` to `letter_id`, instead of
   `&letter.message_id`, so that each signature is a letter. Run
   `cargo test -p letterbox --test test second_signature`: a provider that signs
   one message with two keys, as it does while it rotates them, now has it
   delivered twice.
2. In `deliver`, write the letter's mark with `set` instead of `set_exclusive`.
   Run `cargo test -p letterbox --test test delivers_once`: two deliveries of
   one letter in one block write the same value, and identical plain writes do
   not conflict, so both land, and Alice pays twice.
