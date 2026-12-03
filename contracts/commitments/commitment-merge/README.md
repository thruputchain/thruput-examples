# Merging two committed notes

This is an early sketch of how to mix on and off-chain privacy features on
thruput. They are simple-ish examples showcasing a couple variations on
Pedersen commitments to hide an attribute on a transaction. In particular we're
interested in showcasing how much more can be implemented in a smart contract
on Thruput since it unlocks so much more compute!

This is a teaching example. Can a contract combine two notes without seeing their amounts or letting their owner spend either note twice?

Suppose a shop receives two payments from the same customer, one for 3 units and one for 4. Each payment leaves a note in the shop's wallet. The shop wants one note worth 7 to keep track of. This example starts after the payments. The shop owns both notes, and the contract must let it combine them without creating extra value or spending either note twice.

The ledger represents each amount with a *Pedersen commitment*. A commitment fixes the amount and hides it using a random number called a blinding. The shop knows the amounts and blindings. The merge call needs only public data.

## Direct merge

The shop calls `merge_direct()` with no arguments. The contract adds the two commitments, marks the input pair as spent, and records the sum as the output. The amounts add, and so do the blindings. The test uses blindings of 11 and 17 for reproducibility. The wallet independently computes a commitment to 7 with blinding 28 and compares it with the stored output.

### Run the merge

From the repository root:

```sh
cargo test -p commitment-merge --locked --test test
thruput test -p commitment-merge --show-output
```

The first command runs the native test. The second runs the compiled RV32 contract in the SDK executor. Start with the direct merge line. Here is one run with SDK 0.64.0 and CLI 0.48.1:

```text
RV32 direct merge: 134107 gas, one two-term MSM
```

The two terms are the two input commitments. The gas covers the whole call with storage fees disabled. Only the account that initialized the contract can merge its pair. If two calls spend the same pair in one block, only one write commits. After the block advances, another merge returns `AlreadySpent`.

## Merge with a fresh blinding

The test starts again with a second copy of the same two notes. Suppose the customer also knows the amounts and blindings for both payments. They can work out the direct output's blinding by adding 11 and 17 to get 28. The shop can instead choose a fresh blinding that it keeps in its own wallet. The customer still knows the total is 7 and can see which notes were merged. The new blinding stays with the shop.

With a fresh blinding, the output commitment differs from the point the contract gets by adding the inputs. The shop supplies a proof so the contract can accept that output and still enforce the same total.

- **Off chain**, the shop’s wallet picks a fresh blinding, commits to 7, and makes a 64-byte Schnorr proof that the amount is conserved.
- **In the contract**, `merge(output, proof)` checks the proof against the two input commitments. Both merge methods check the caller and consume the pair with one exclusive write.
- **In the node runtime**, the same Ristretto255 multi-scalar multiplication (MSM) syscall computes a weighted sum of points for either method. For the direct merge the contract adds two points with weight 1. For the proof it checks whether five terms cancel.

> *Implementation detail — why Ristretto255?*
>
> *These commitments add in its prime-order group. The node already used the Dalek curve library through its Ed25519 dependency, so the runtime could expose that arithmetic to contracts through one experimental syscall. [Runtime change](https://github.com/thruputchain/hogd/pull/4772).*

The second line from the RV32 test is for the merge with a fresh blinding:

```text
RV32 merge with proof: 184887 gas, one five-term MSM
```

## Read the proof

1. Start in [the caller](tests/common/prover.rs). A commitment is `value × H + blinding × B`. Here `B` is the Ristretto255 basepoint and `H` is a second generator derived by hashing a public label to the group. The holder recreates the two input commitments and chooses a fresh blinding for the output. To use the output later, the holder must keep its amount and blinding.
2. Let `D = left + right − output`. When the amounts add up, the value terms cancel. The holder knows the remaining blinding `r = left_blind + right_blind − output_blind`, so `D = rB`. To prove this, the holder picks a fresh random number `k` and computes the point `R = kB`. The holder and contract compute the same challenge `c` from a hash of the proof label, the network, contract, owner, ordered inputs, output, and `R`. The proof contains `R` and the response `s = k + c × r`. Keep `k` secret and choose a new one for each proof.
3. The contract checks `sB = R + cD`. Substitute `left + right − output` for `D` and move all terms to the left. This gives `sB − R − c × left − c × right + c × output = 0`. In [the contract](src/lib.rs), `conserved` sends those five terms to `crypto::ristretto255_msm` and checks that the result is the identity point, the group's zero. If the amounts differ, `D` still contains a multiple of `H`. The proof relies on nobody knowing a scalar that expresses `H` as a multiple of `B`.

The same division of work is possible on other chains. [Solana](https://solana.com/docs/core/programs/syscall-reference) exposes Ristretto MSM. [Soroban](https://docs.rs/soroban-sdk/latest/soroban_sdk/crypto/bls12_381/struct.Bls12_381.html#method.g1_msm) and [Ethereum](https://eips.ethereum.org/EIPS/eip-2537) expose MSM on BLS12-381. Using that group would require new commitments and proofs.

**Exercise.** In [the test](tests/common/mod.rs), find `prove(8, network, addr, owner)` in `invalid_cases`. Change 8 to 7. Predict what will happen, then rerun the native test above. Look for `unwrap_err()` on an `Ok` value. The test expected `InvalidProof`, and the merge succeeded because 3 + 4 equals 7. Change the value back to 8 and rerun the test. It should pass.

## From merging notes to paying an invoice

Now give the shop a reason to choose the amounts. It owes a supplier 5, has one note worth 7, and wants to keep 2 as change. The supplier wants to check the invoice without publishing the price to everyone on the ledger.

The merge had one output, so preserving the total fixed its value at 7. A payment has two outputs. Both 5 + 2 and 8 + (−1) add up to 7. The payment contract must check that each hidden amount is in range as well as checking the sum. The supplier separately checks that its note is worth the agreed 5.

Continue with [Pay an invoice and keep the change](../payment-change/README.md) to run that transaction.
