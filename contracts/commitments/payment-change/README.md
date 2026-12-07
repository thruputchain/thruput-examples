# Pay an invoice and keep the change

A shop has one 7-unit note and owes its supplier 5. Publishing the price of every invoice would expose their trading terms to other ledger users. The shop pays 5 to the supplier and keeps 2. The supplier needs to check its invoice, and validators need to reject a payment that creates money. The [merge lesson](../commitment-merge/README.md) introduced conservation for a single output. Here the shop chooses two amounts privately.

The test starts each contract with a commitment to 7 owned by the account that initializes it. It uses the same generator and blinding (28) as the direct merge example. This is a reproducible starting balance. Each contract has its own note ledger.

## Who checks what?

1. **The shop prepares the payment off chain.** Its wallet commits to 5 for the supplier and 2 for itself, with a fresh, independent blinding for each. It makes a Schnorr proof that the outputs add up to the input. It also makes a 64-bit range proof for each output. Conservation alone would accept 8 and −1 as another way to make 7. [Wallet code](tests/common/wallet.rs)
2. **The contract checks the spend.** The caller must own the unspent input. The contract checks both ranges and the sum using the existing Ristretto255 MSM syscall. The proofs bind the network, contract, payer, recipient, input and ordered outputs. In one transaction it marks the input spent and records two new notes, one owned by the supplier and one by the shop. [Contract](src/lib.rs)
3. **The supplier checks the invoice off chain.** The shop privately gives the supplier the amount and blinding for its note. The supplier checks the amount against its invoice, recomputes the public commitment, and checks that the confirmed payment recorded that commitment as an unspent note owned by the supplier. A valid transaction that pays 5 still leaves a 6-unit invoice underpaid. The shop checks its own change independently. [Receipt check](tests/common/mod.rs)

The ledger shows who paid whom, which input was spent, and both output commitments. The example publishes all amounts for teaching. In a wallet using private openings, ledger users who know only the 7-unit input can see the possible splits. Someone who also knows the invoice amount can infer the change. Knowing an amount does not reveal its independently chosen blinding.

*Implementation detail.* The wallet calls the Bulletproofs library’s `RangeProof::prove_single` once for the payment and once for the change. Off chain, a verifier can check the same proof bytes with `verify_single`. The contract implements the one case this payment needs, a single unsigned 64-bit amount per proof. It checks the two proof equations separately and uses Thruput’s existing Ristretto255 multiscalar multiplication (MSM) syscall for each. The runtime needs no Bulletproofs-specific syscall. [Wallet](tests/common/wallet.rs) · [Contract verifier](src/range.rs)

## Run it

From the repository root:

```sh
cargo test --locked -p payment-change --test test
thruput test -p payment-change --show-output
```

The test rejects a changed recipient, a negative output, an inflated total, and a modified range proof. A competing spend of the same input fails at commit. After confirmation the supplier can spend its 5-unit note and the shop can spend its 2-unit note. Each account is rejected if it tries to spend the other's note.

On SDK 0.64.0 and CLI 0.48.1 the RV32 test measured about 12.2 million gas for the complete payment with storage fees disabled. The transaction carries two 672-byte Bulletproofs and a 64-byte conservation proof. The contract verifier has not had an independent cryptographic audit.

The test passes openings between wallet roles in one process. A deployed wallet would need private delivery, a trusted source of funded inputs, and a way to reconcile each invoice against its confirmed payment exactly once. The example exercises note spending and the recipient’s amount check.

## Prover dependency

The guest uses Dalek 5.1.0. The off-chain test prover uses Bulletproofs 5.0.0, which still depends on Dalek 4.1.3 and clear_on_drop 0.2.5. These dependencies currently fail the repository's advisory check. Requalify the prover when a compatible release is available. [Upstream dependency update](https://github.com/zkcrypto/bulletproofs/pull/32)
