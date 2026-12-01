# Merge two committed notes

Can a contract check that two notes worth 3 and 4 become one note worth 7 without receiving their amounts? A *commitment* hides a value using a random number called a blinding. Once published, the commitment fixes the value. The holder can prove that committed values add up. Moving that check into the contract lets validators enforce conservation at the point of spend.

- **Off chain**, the holder uses the amounts and blindings to make a new commitment and a 64-byte Schnorr proof. Only the output commitment and proof enter the merge call.
- **In the contract**, Rust code checks the caller and the unspent pair, reconstructs the proof statement, and verifies it. One exclusive write consumes both inputs and records the output.
- **In the node runtime**, one Ristretto255 multi-scalar multiplication (MSM) computes a weighted sum of public points. The contract chooses the terms and checks the result. The host operation has no knowledge of notes or spending rules.

Ristretto255 was a practical starting point. These commitments add naturally in its prime-order group, and the node already used the Dalek curve library through its Ed25519 dependency. The [runtime change](https://github.com/thruputchain/hogd/pull/4772) exposed that arithmetic to contracts through one experimental syscall.

Every copy of this example starts with the same two notes. The test uses a value of 3 and a blinding of 11 for the first note, and 4 and 17 for the second. You can use those numbers to recreate both commitments. The test account deploys the contract and calls `initialize` in the same transaction. Only that account can merge the pair.

## Run it

From the repo root, run the same scenario twice:

```sh
cargo test -p commitment-merge --locked --test test
thruput test -p commitment-merge --show-output
```

The first command runs the native contract. The second builds its RV32 artifact and runs it in the SDK executor. The test rejects another caller, a proof for an inflated total, and an output changed after proof construction. The owner's valid proof records the output. A duplicate merge in the same block loses its exclusive write. After the block advances, a second spend returns `AlreadySpent`.

The RV32 test inspects the successful merge's child trace. It checks that exactly one Ristretto255 MSM received 320 bytes and returned the identity point. The printed gas covers the caller's invocation of the whole merge, including contract checks and storage. On SDK 0.64.0 and CLI 0.48.1, one run used 184,823 gas.

## Read the proof

1. Start in [the caller](tests/common/prover.rs). A commitment is `value × H + blinding × B`. Here `B` is the Ristretto255 basepoint and `H` is a second generator derived by hashing a public label to the group. The caller recomputes both fixture commitments, chooses a fresh output blinding, and draws a fresh proof nonce. A holder that will use the output later must keep its amount and blinding.
2. Let `D = left + right − output`. When the values add up, the value terms cancel. The caller knows the remaining blinding `r = left_blind + right_blind − output_blind`, so `D = rB`. The caller sends the nonce point `R = kB` and the response `s = k + c × r`. The challenge `c` binds the network, contract, owner, ordered inputs, output, and nonce point.
3. In [the contract](src/lib.rs), `conserved` packs five public scalar/point pairs for the SDK's experimental `crypto::ristretto255_msm`. It checks `sB − R − c × left − c × right + c × output = 0`. The runtime checks the point and scalar encodings. The contract owns the transcript, owner check, and one-time spend record.

The only admitted inputs are the two fixed commitments whose openings the test checks. They are distinct and bounded, their sum is below the group order, and there is exactly one output. These conditions let this example omit range proofs. Accepting arbitrary inputs would require an admission rule. Allowing splits would also require a way to bound each output.

The same division of work is possible on other chains. [Solana](https://solana.com/docs/core/programs/syscall-reference) exposes Ristretto MSM. [Soroban](https://docs.rs/soroban-sdk/latest/soroban_sdk/crypto/bls12_381/struct.Bls12_381.html#method.g1_msm) and [Ethereum](https://eips.ethereum.org/EIPS/eip-2537) expose MSM on BLS12-381. Using that group would require new commitments and proofs.

**Exercise.** Change the contract address used by the caller when it builds the proof. The verifier derives a different challenge and leaves the pair unspent.
