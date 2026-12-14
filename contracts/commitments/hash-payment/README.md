# Pay four invoices with one hash-based proof

A shop has one 34-unit note. It owes four suppliers 5, 6, 3 and 8 units. Each supplier needs to check its own payment. The shop wants to keep each supplier’s price private. Anyone who reads the ledger should still be able to check that the shop spent the note only once and that the five new notes preserve the total.

This example uses the [same invoice and change idea](../payment-change/README.md) with a different building block. The wallet proves the payment off chain. The contract runs a hash-based STARK verifier as ordinary RV32 code. One successful call marks the input spent, gives each supplier a note, and returns 12 units in change to the shop.

## Follow the payment

1. **Start with one note.** Deployment and initialization give the shop a note with a fixed, public opening. An opening contains the amount and a salt. Hashing them with Tip5 produces the commitment that identifies the note. The contract stores its owner and whether it has been spent. The fixed opening lets anyone reproduce the starting balance for this lesson.
2. **Build the proof off chain.** The wallet chooses fresh salts for all five outputs. It proves that it knows all six openings, that each amount fits in an unsigned 64-bit integer, and that the input equals the sum of the outputs. The public statement includes the network, contract, payer, four recipients in order, and six commitments. See the [wallet](src/lib.rs) and the [program it proves](src/payment.tasm).
3. **Settle in one contract call.** The shop signs a wallet transaction. The payment contract checks that the caller owns the unspent input and that every output is new and distinct. It reconstructs the public statement and verifies the proof before writing any notes. The [contract](guest/src/main.rs) owns the spending rules. The [verifier](verifier/src/lib.rs) needs no curve operation or proof-specific host call.
4. **Check an invoice.** The first supplier receives its opening privately. It checks that the amount is 5, recomputes the commitment, and reads that note from the contract to confirm ownership and unspent status. A proof that balances the books would also allow a different split. The supplier's invoice check establishes that it received the agreed amount.

The test supplies the invoice amounts and simulates private delivery in one process. On the ledger, the payer, recipients and links between notes are public. The hash-based proof replaces the curve-based payment proof. The wallet still signs transactions with Ed25519. The experiment explores a post-quantum alternative for the payment proof alone.

## Run it locally

This lesson runs in the local SDK executor with larger code, memory and calldata limits. See [what fits today](#what-fits-today) for the measurements.

Use Thruput CLI 0.49.0, SDK 0.67.0, Rust nightly-2026-07-01 with the `wasm32-unknown-unknown` and `riscv32im-unknown-none-elf` targets, and LLVM 23.1.6. The build also uses Python 3 and `patch`. Set `LLVM_BIN` to the directory containing `opt` and `llc` if they are outside your PATH. The SDK downloads its native test library (test-ffi 0.45.1) on the first build. For an offline installation set `HOGD_FFI_LIB_DIR` to the directory containing the library and `bindings.rs`. On macOS add that directory to `DYLD_LIBRARY_PATH`.

Run these commands from this directory. The build compiles the upstream verifier to LLVM IR and emits RV32 instructions. The verifier build takes several minutes.

```sh
rustup target add --toolchain nightly-2026-07-01 wasm32-unknown-unknown riscv32im-unknown-none-elf
out=$(mktemp -d)
./build.sh "$out"
HASH_PAYMENT_ARTIFACT="$out/guest-build/thruput/hash_payment_contract.rv32a" \
  cargo test --release --locked --lib --test payment -- --nocapture
```

The [signed payment test](tests/payment.rs) first tries a different signer, swaps two recipients and changes one word of the proof in separate transactions. The contract rejects all three attempts, accepts the original payment, then rejects a second spend of the same input. Each supplier checks its note and the shop confirms its change.

In one run the proof was 638,712 bytes. The payment call carried 639,080 bytes, and the signed wallet transaction was 639,368 bytes. Wallet execution used 767,127,784 gas, including 759,215,687 for the verifier. Your numbers will vary because each proof uses fresh randomness.

## Try a different split

In [the test](tests/payment.rs), keep the original `invoices` and change the line that creates the payments to this one.

```rust
let payments = [4, 7, 3, 8].map(|amount| Opening::new(amount).unwrap());
```

Rerun the test with the same artifact. The contract accepts the proof because the total still balances. The first supplier’s check fails because it expected 5 and received 4.

## What fits today

A direct payment carries about 640 kB of proof data. The default 64 KiB calldata limit cannot carry it in one call. The teaching artifact also has about 333 kB of RV32 code, above the default 262,144-byte code limit. The local SDK test allows 1 MiB of calldata and 336 KiB of code. The guest reserves 128 KiB for its stack within 4.5 MiB of memory. The reported gas covers wallet dispatch and contract execution. Signature verification time and block production are outside that measurement.

In a separate SDK experiment, we added upload and finish calls to the contract and compared both delivery paths on that build. The shop uploaded the proof in chunks. Only the final call verified it and spent the note. In a paired run, the direct signed payment was 643,088 bytes. Staging took 13 signed transactions, at most 61,760 bytes each, and used 3.3% more execution gas. Staging fits the 64 KiB call limit. The verifier still needs larger code and memory limits.

*Implementation detail.* The guest uses the pinned SDK’s low-level entrypoints to read the proof directly into the verifier’s buffer. The verifier pins a 40-byte program digest. Its larger footprint comes from compiling the general Triton STARK verifier into the contract. The build specializes the Tip5 squaring arithmetic for RV32 and emits machine code from upstream LLVM IR. This build and its RV32 adaptation have not had a cryptographic audit.
