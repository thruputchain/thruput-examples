# Cross-call: call another contract

Learn to use a generated client inside a contract. This contract calls the
[Fibonacci](../fibonacci/README.md) contract, so it needs that contract too.
It shows a successful call, an error the callee forwards, and an error the
caller wraps in its own type. The
[error-handling examples](../error-handling-caller/README.md) cover catching
errors in detail.

## Run

Complete the [setup](../../README.md#setup)
and read [Fibonacci](../fibonacci/README.md). From the repo root:

```sh
cargo test -p cross-call --locked
```

Expected: **7 tests pass**. The fixture registers both contracts, so no separate
deployment or running node is needed. Tests check return values and events from
both contracts.

## Read

1. [Contract](src/lib.rs): calls through `FibonacciClient`. The callee's
   address is an `Address<FibonacciClient>`, typed by the client it is called
   through; `fib_address.client()` returns that client.
2. [Tests](tests/test.rs): caller/callee setup and error behavior.

## Try a change

Add another valid Fibonacci input to the success test. Compare a direct
`compute` call with `try_compute` when the input exceeds 30.

Next: [Error-handling callee](../error-handling-callee/README.md) and
[caller](../error-handling-caller/README.md).
