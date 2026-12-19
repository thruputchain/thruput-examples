# Permit relayer: deliver a signed permit to a token

The [permit wallet](../wallet/README.md) mints a grant auth token from an
owner's signature. The grant is valid only in the transaction that mints it, so
one frame must call the wallet and then the ERC20. This contract makes both
calls. Anyone can call `relay`, as anyone can submit an ERC-2612 `permit`. It
has no storage.

A client can make the same two calls without this contract: a native
DefaultWallet transaction passes the grant from the first call to the second.
See the [TypeScript permit example](../../../examples/typescript/README.md#10-approve-a-spend-with-a-signed-permit).

## Run

The relayer has no tests of its own. The permit wallet's tests use it. From the
repository root:

```sh
cargo test -p permit-wallet --locked
bash contracts/permit/live.sh
```

## Read

- [Relayer](src/lib.rs): reads the signed request, calls the wallet, then calls
  the ERC20 with the grant.

Next: [Stellar account](../../stellar-account/README.md) for accounts with several
signers.
