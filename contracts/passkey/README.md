# Passkey: an account you sign for with Face ID, checked in contract code

A passkey is a key pair your phone or laptop keeps for you. You unlock it with
Face ID, a fingerprint or a PIN; its secret never leaves the device's secure
hardware; and iCloud Keychain or Google Password Manager syncs it to your other
devices, so there is no seed phrase to write down. Every major browser makes
them, through WebAuthn.

A passkey signs with ECDSA on P-256, which chains rarely check natively.
Ethereum needed a precompile (RIP-7212, then EIP-7951) and Stellar a host
function (CAP-51) to make it affordable. Thruput needs neither: this account
checks the signature in ordinary RV32 contract code, for 9.3 million gas.

That is too much to spend on every payment, so the passkey can also open a
**session**. One Face ID prompt registers an Ed25519 key that the client made,
with the chain itself, as the account's key: until a time the passkey signs, for
payments up to a limit the passkey signs. The client then signs ordinary
transactions for the account, which the chain admits like any other, and the
account checks only the session's terms.

What makes it a Thruput example:

- **P-256 in contract code.** Montgomery arithmetic on 32-bit limbs and
  Jacobian points, with no precompile: 9.3 million gas a signature, 41 KiB of
  code, under 1 KiB of stack.
- **Session keys the chain checks.** A contract can register keys for its own
  address. The session key is the account's only registered key, so the chain,
  not the contract, checks every transaction it signs.
- **A limit that holds within a block.** What a session may still pay is a
  mergeable integer, one for each session. Several payments signed into one
  block each pass the contract's check alone, and the runtime lets in only as
  many as the limit covers.
- **Operations in any order.** A passkey operation carries a nonce and an
  expiry, as a transaction does, and is consumed once. Nonces need no order, so
  two operations land in one block.
- **A real browser's signature.** One test carries out an assertion that
  Chromium's WebAuthn implementation made.

Read [Counter](../counter/README.md), [Permit](../permit/README.md) and
[Stellar account](../stellar-account/README.md) first.

## Read in this order

| File | What it does |
| --- | --- |
| [`src/p256.rs`](src/p256.rs) | P-256 ECDSA verification: Montgomery arithmetic modulo `p` and `n`, point doubling and addition, and Shamir's trick. Pure, and usable off chain. |
| [`src/webauthn.rs`](src/webauthn.rs) | A WebAuthn assertion: the relying party, the flags, the client data, and the signature over them. |
| [`src/implementation.rs`](src/implementation.rs) | The account: passkey operations, their relayers and tips, and sessions. |

## Run

Complete the [setup](../../README.md#setup). From the repository root, without
a node or npm:

```sh
cargo test -p passkey --locked
```

Expected: **34 tests pass**, and 4 tests are ignored: 3 RV32 tests and a live
one.

[`tests/p256.rs`](tests/p256.rs) (9) checks the arithmetic against signatures
made elsewhere: RFC 6979's test vectors, and signatures from OpenSSL with fresh
keys, digests of all ones and of one among them. A changed bit, another key, or
an `r` or `s` out of range fails. The generator has order `n`.

[`tests/webauthn.rs`](tests/webauthn.rs) (2) checks base64url against Python's,
and reads client data strictly: an origin that only starts with the account's,
a registration's client data, members out of order, a cross-origin frame, and
client data longer than any browser's are each refused.

[`tests/test.rs`](tests/test.rs) (21) runs the account. The passkey pays, and
the relayer is tipped. An operation runs once, even with two copies in one
block; only its relayer submits it, and it expires; anyone prunes it afterwards.
Two operations land in one block. Another relying party, another origin, an
unverified user, a cross-origin frame, another operation, another passkey and
truncated data are each refused with their own error. The account computes the
same challenge as the client. A session registers its key with the chain,
which the native executor's own verifier then admits; it pays up to its limit,
in one block or several; an expired one ends at its next payment; anyone closes
an expired one, and either key ends a live one; a new one replaces the old. A
session that changes in the block of a payment ends the block as the old session
less the payment, or as the new one whole, in either order.

[`tests/chromium.rs`](tests/chromium.rs) (2) carries out a real assertion. The
page `http://localhost:8765` made a passkey in Chromium's virtual authenticator,
and asked it to sign an operation's challenge. The account opens the session it
asks for, and refuses the same assertion with one byte added to its client data.

Expected exceptions can appear in the output; the final result is what
determines success.

With the CLI installed, build the RV32 artifact the guest tests load, and run
them:

```sh
thruput build -p passkey
thruput test -p passkey
```

They run, in the RV32 guest:

| Run | Gas |
| --- | ---: |
| Take a passkey: `initialize`, which checks the key is on the curve | 52k |
| A passkey payment: `execute`, the costliest of 16 runs (four keys, four operations each) | 9.31M |
| Open a session: `execute` | 9.33M |

`EXECUTE_GAS`, 16 million, is what a relayer should give `execute`. A session
payment checks no signature in the contract: the chain checks the session key's
Ed25519 signature, as it does any transaction's.

[`tests/testkit_passkey.rs`](tests/testkit_passkey.rs) runs the account on a
live devnode, where the chain checks real signatures. A passkey opens a session.
Then the session key signs its own transactions, calling `pay` through its
encoded entrypoint: one within the limit pays, one past what remains is
admitted and reverts, and one signed by another key is refused at admission.
[`live.sh`](live.sh) builds the artifact and runs it, with the devnode toolchain
(`thruput toolchain install`):

```sh
bash contracts/passkey/live.sh
```

## A passkey operation

The passkey signs an `Operation<Request>`, the wire form of the SDK's signed
operations, as a permit wallet's Ed25519 key does:

```text
Operation { block_expiry_height, nonce, body: Request { relayer, tip, action } }
action = OpenSession { key, token, limit, expires } | Pay { token, to, amount } | EndSession
```

Its challenge is `sha256` of the standard signed-operation preimage, which
binds the network, the account, the nonce and expiry, and the body and its type.
The browser puts the challenge in its client data, and the authenticator signs
`authenticatorData || sha256(clientDataJSON)`. `execute` checks, in this order:

1. the expiry, the replay cache, the relayer and the tip, which cost little;
2. the lengths, the relying party's hash, and the flags: present and verified;
3. the client data: `{"type":"webauthn.get","challenge":"<the challenge>","origin":"<the origin>"`,
   byte for byte, and not followed by `"crossOrigin":true`;
4. the signature, under the passkey.

Then it consumes the pair, pays the relayer its tip in native tokens, and does
what the action asks.

From a browser, a client:

1. Makes the passkey with `navigator.credentials.create`, asking for algorithm
   `-7` (ES256) and `userVerification: "required"`. The key's `x` and `y` are
   the last 64 bytes of `response.getPublicKey()`. A factory deploys the account
   and calls `initialize(key, rp_id, origin)` in the same frame.
2. Builds an operation with a random nonce, and asks the account for its
   `challenge` (a read-only call), or computes it.
3. Calls `navigator.credentials.get` with that challenge and
   `userVerification: "required"`, and unwraps the DER signature into `r` and
   `s`, 32 bytes each.
4. Hands all of it to a relayer, which calls `execute` with `EXECUTE_GAS`.

## A session

| Slot | Key | Weight |
| --- | --- | --- |
| 0 | The session's Ed25519 key, while there is one | 1 |

`initialize` sets the weight the chain requires to 1, and registers no key, so
the chain admits no transaction for the account until a session opens: not
even an unsigned one, which a weight of 0 would admit. `OpenSession` registers
the session key in slot 0, replacing any key there. Registration lands with the
block, so the session key's transactions are admitted from the next block.

`pay(to, amount)` must be the transaction's root invocation, which only the
session key can sign. It pays in the session's one token, out of the session's
own budget: each session has a number, and its budget is kept under it. A new
session's budget is a new cell, and opening it deletes the last session's, so a
payment by the last session's key in the same block conflicts with the change,
rather than merging into the new budget. Past the session's
expiry it pays nothing: it ends the session, removing the key, and returns
`false`, where a refusal would change nothing and leave the key registered. The
session key may also end its session at any time with `close_session`, as may
the passkey with `EndSession`, and anyone may end one that has expired.

## Incentives, denial of service, and limits

| Concern | Design | Test |
| --- | --- | --- |
| A copied operation | It names its relayer. Anyone else who submits it, say a copy from the mempool, is refused before the signature check, and cannot take the tip. | `only_the_named_relayer_submits` |
| Replay | The `(nonce, expiry)` pair is consumed once, written exclusively, so two copies in one block conflict. Expiry refuses it for good, and anyone may then prune the pair. | `an_operation_runs_once`, `two_copies_in_one_block_run_once`, `an_expired_operation_is_refused_and_can_be_pruned` |
| A phishing site | An authenticator signs only for the relying party its passkey belongs to. The account also checks that relying party's hash, the one origin it trusts (not a subdomain of it), and refuses a page framed by another site. | `the_assertion_must_be_this_passkeys_on_this_site`, `the_client_data_is_read_strictly` |
| A phone in someone else's hands | The authenticator must report the user verified, by biometrics or a PIN; a tap is not enough. | `the_assertion_must_be_this_passkeys_on_this_site` |
| Paying for the check | The relayer pays the gas, and the passkey signs a tip for it, paid only if the operation succeeds. | `the_passkey_pays_and_the_relayer_is_tipped` |
| Garbage assertions | The cheap checks come first, and the relayer pays for its own refusals. Authenticator data is at most 256 bytes and client data 1 KiB, which bounds the gas and the guest memory a check can take. | RV32 tests |
| Overspending a session in one block | The remaining limit is a mergeable integer. Each payment checks it as the block began, and the runtime admits only as many payments as it covers. | `payments_in_one_block_share_the_limit` |
| Mixing two sessions' budgets | Each session's budget is its own cell. A change deletes the last one's, so a payment beside it in the block conflicts, whatever the two limits. | `a_session_change_and_a_payment_in_one_block_do_not_mix` |
| A leaked session key | It pays only the session's token, only up to its limit, only until its expiry, and through `pay` alone. The passkey can end it at any time, and anyone may once it has expired; a payment past its expiry ends it too. | `an_expired_session_ends_at_its_next_payment`, `anyone_closes_an_expired_session`, `a_session_ends_early_from_either_key` |
| Storage | Only the passkey and the session key make the account write. Anyone else can only delete: a pruned pair or an expired session. | |

What it does not protect against:

- The chain charges the account the fee of every transaction the session key
  signs, even one the account refuses. A leaked session key can spend fees
  for as long as it is registered, which past its expiry lasts until someone
  closes the session. Keep sessions short, and close them.
- Lose every copy of the passkey and the account is lost. Synced passkeys
  survive a lost phone; a real wallet would also take a second passkey, or a
  guardian.
- `(r, n - s)` is a second valid signature of the same assertion. That is
  harmless here, because the account consumes the operation, not the signature.
- A relayer can sit on an operation until it expires. The user can sign another
  for another relayer. A relayer should simulate before it submits: an operation
  that fails, say for want of funds, costs it the gas and pays no tip.
- The signature counter is not checked: a synced passkey always reports zero.
- The arithmetic does not run in constant time. A verifier computes only on
  public data, so it need not.

## Try a change

1. In `webauthn.rs`, drop `USER_VERIFIED` from `required`. Run
   `cargo test -p passkey --test test the_assertion`: a tap with no biometric or
   PIN now moves money.
2. In `pay`, replace `try_strict_inc` with a read and a write:
   `let mut budget = self.budgets.at_mut(&session.number); let left = budget.get(); ensure(left >= amount, PasskeyError::OverLimit); budget.set(left - amount);`.
   Run `cargo test -p passkey --test test payments_in_one_block`. Two payments
   of 300 against a limit of 500 now both land: each writes the same 200, and
   identical writes do not conflict.
