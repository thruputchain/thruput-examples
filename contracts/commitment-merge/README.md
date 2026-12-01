# Merge two committed notes

Can a contract check that two notes worth 3 and 4 become one note worth 7 without receiving their amounts? A *commitment* hides a value using a random number called a blinding. Once published, the commitment fixes the value. The holder can prove that committed values add up. Moving that check into the contract lets validators enforce conservation at the point of spend.

- **Off chain**, the holder uses the amounts and blindings to make a new commitment and a 64-byte Schnorr proof. Only the output commitment and proof enter the merge call.
- **In the contract**, Rust code checks the caller and the unspent pair, reconstructs the proof statement, and verifies it. One exclusive write consumes both inputs and records the output.
- **In the node runtime**, one Ristretto255 multi-scalar multiplication (MSM) computes a weighted sum of public points. The contract chooses the terms and checks the result. The host operation has no knowledge of notes or spending rules.

Ristretto255 was a practical starting point. These commitments add naturally in its prime-order group, and the node already used the Dalek curve library through its Ed25519 dependency. The [runtime change](https://github.com/thruputchain/hogd/pull/4772) exposed that arithmetic to contracts through one experimental syscall.

Every copy of this example starts with the same two notes. The test uses a value of 3 and a blinding of 11 for the first note, and 4 and 17 for the second. You can use those numbers to recreate both commitments. Anyone reading the test knows the total is 7. The contract still has to verify that the submitted output commits to that total. The test account deploys the contract and calls `initialize` in the same transaction. Only that account can merge the pair.

## Run it

From the repo root, run the same scenario twice:

```sh
cargo test -p commitment-merge --locked --test test
thruput test -p commitment-merge --show-output
```

The first command runs the native test. The second builds the RV32 contract and runs the same test in the SDK executor. With SDK 0.64.0 and CLI 0.48.1, the second command printed this line for the successful merge.

```text
RV32 merge call: 184823 gas, one Ristretto255 MSM
```

The gas covers the whole merge call, including the contract checks and storage write. The test also checks what happens when two calls try to spend the pair in one block. Both see the same unspent pair, but only one can commit its write. After the block advances, another merge returns `AlreadySpent`.

## Read the proof

1. Start in [the caller](tests/common/prover.rs). A commitment is `value × H + blinding × B`. Here `B` is the Ristretto255 basepoint and `H` is a second generator derived by hashing a public label to the group. The holder recreates the two input commitments and chooses a fresh blinding for the output. To use the output later, the holder must keep its amount and blinding.
2. Let `D = left + right − output`. When the amounts add up, the value terms cancel. The holder knows the remaining blinding `r = left_blind + right_blind − output_blind`, so `D = rB`. To prove this, the holder picks a fresh random number `k` and computes the point `R = kB`. The holder and contract compute the same challenge `c` from a hash of the proof label, the network, contract, owner, ordered inputs, output, and `R`. The proof contains `R` and the response `s = k + c × r`.
3. In [the contract](src/lib.rs), `conserved` sends five scalar/point pairs to `crypto::ristretto255_msm` to compute `sB − R − c × left − c × right + c × output`. For a valid proof the terms cancel. The contract checks that the runtime returned the identity point, the group's zero.

The contract accepts only the two input commitments to 3 and 4. With one output, conservation fixes its value at 7. With two outputs, 8 and −1 would also add up to 7. To allow a split into unsigned amounts, the contract would need to check the range of each output.

The same division of work is possible on other chains. [Solana](https://solana.com/docs/core/programs/syscall-reference) exposes Ristretto MSM. [Soroban](https://docs.rs/soroban-sdk/latest/soroban_sdk/crypto/bls12_381/struct.Bls12_381.html#method.g1_msm) and [Ethereum](https://eips.ethereum.org/EIPS/eip-2537) expose MSM on BLS12-381. Using that group would require new commitments and proofs.

**Exercise.** In [the test](tests/common/mod.rs), find `prove(8, network, addr, owner)` in `invalid_cases`. Change 8 to 7. Predict what will happen, then rerun the native test above. It expects `InvalidProof`, but the merge now succeeds because 3 + 4 equals 7. Change the value back to 8 and rerun the test. It should pass.
