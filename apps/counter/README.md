# Counter app

A counter with development signing for concurrent button and keyboard updates.
No wallet connection or approval prompts are needed. Holding a key repeats;
Escape stops capture.

**What it shows:** many transactions in flight at once. Increments and
decrements to one `Balance` merge, so they do not conflict, even in the same
block. For the contract, start with [Counter](../../contracts/counter/README.md).
For a simple counter app with a browser wallet, run
`thruput new --template counter-app`.

**Contracts:** [Counter](../../contracts/counter/README.md).

## Local setup

Complete [root setup](../../README.md#setup) and run `npm ci` from the root. Use
CLI 0.50.0-rc.1 or newer with its compatible managed runtime.
In a separate terminal:

```sh
thruput node --port 9545 --json
```

In the setup terminal:

```sh
npm run setup:local --workspace apps/counter
npm run dev --workspace apps/counter
```

Open **http://127.0.0.1:5175**. Every setup run builds the contract/bindings,
creates a named Counter Operator and bound wallet, funds the operator, then
deploys, funds, and initializes Counter to 1,000,000 in one transaction.
It verifies that value against a snapshot containing the confirmed deployment,
finishes the testkit report, then atomically replaces `.env.local`. A funding,
deployment, verification, or report-write failure keeps the previous file.
Restart the app after setup. The server keeps the private development signer; browsers receive
only public configuration and signatures for the two allowed counter calls.

Overrides: `THRUPUT_RPC_URL` (default `http://127.0.0.1:9545`), `COUNTER_APP_ENV`
(environment output), and `COUNTER_ARTIFACT` (compiled artifact). Paths resolve
from the repo root.

Contract generation uses `thruput` from `PATH`. Set `THRUPUT_CLI` only to use a
different CLI executable.

The SDK discovers the network identity, then testkit binds the run to it.
Discovery is not an independent trusted network check. Optionally set
`THRUPUT_NETWORK_ID` or `THRUPUT_RUNTIME_MANIFEST` to check an expected network. If both are supplied,
their network hashes must agree.

### Setup records

Each run prints its report path under `.local/counter-setup/<run>/transactions/`,
beside the environment output. `transactions/report.json` is testkit's public record:

- `actors` maps `Counter Operator` to its wallet address.
- `steps` records funding, deployment, and verification. Deployment metadata includes
  the predicted Counter address and initial value.
- `attempts` contains the faucet funding and deployment. Each has its execution
  outcome, and its hash when one is known: `succeeded`, `failed`, `notSubmitted`, or `unknown`.
  The deployment also has its receipt.

`transactions/evidence/` holds restricted signed evidence saved before dispatch.
`key.json` keeps the private operator seed and account nonce separately, including
when setup fails. Private files are owner-readable only. There is no custom manifest.

The terminal prints the wallet, predicted Counter address, and transaction hashes.
If a send response is lost, setup observes the signed transaction instead of
sending it again. A transaction still unconfirmed when the wait ends stays
unknown; setup never resubmits automatically.
`reconcileRun("<run>/transactions", client)` observes the original funding and
deployment without sending them again or changing the saved report. If the
funding attempt has no hash, call the faucet's `requestAirdropAttempt` with the
`clientNonce` saved in its intent, never a new nonce: a new nonce can fund twice.

When `report.json` shows the `verify-counter` step as `completed`, the chain
state was checked. The environment is
published afterward; the environment file and final `Counter ready` message confirm
that publication. Testkit's `createKeyFile` saves the key before funding.
`scripts/index.ts` keeps configuration, calls, and assertions visible. Expected state
comes from the configured initial value, independently of transaction results.

## Where the Thruput code is

- [`server/transactions.ts`](server/transactions.ts): builds and signs the two
  allowed calls (`increment` and `decrement`) with the development key.
- [`src/thruput/client.ts`](src/thruput/client.ts): sends signed transactions,
  and reads receipts and the signer balance.
- [`src/thruput/use-counter-value.ts`](src/thruput/use-counter-value.ts): reads
  the counter with the generated binding.
- [`src/transactions/engine.ts`](src/transactions/engine.ts): a bounded queue
  that sends up to 16 transactions at once and observes up to 16 receipts at
  once, in a Web Worker.

## Behavior

- All updates use the server's development signer. Configure
  `COUNTER_SIGNING_PRIVATE_KEY` through setup to enable updates.
- Confirmation does not block the next submission. Full queues stop new inputs.
- A transaction with no receipt after 20 seconds shows as unknown, and the app
  keeps checking its hash. It never sends a new transaction in its place. See
  [When a write times out](../../examples/typescript/README.md#when-a-write-times-out).
- Session statistics measure this browser's confirmed work, not network
  throughput. A reload clears them, but does not cancel transactions already sent.
- **Top up Signer** requests test native tokens. The server applies a 10-minute
  in-memory cooldown, and the faucet has its own limits. Use one server replica.

## What this example leaves out on purpose

- A browser wallet. The development key lives on the server, which signs only
  the two counter calls. Never use this pattern with a real key.
- Saving transactions across a reload. The Voting app shows that pattern.

## Commands and deployment

Run `npm run <command> --workspace apps/counter`:

| Command                       | Purpose                                                     |
| ----------------------------- | ----------------------------------------------------------- |
| `dev`                         | Vite UI and signing/RPC server                              |
| `generate:contracts`          | Build Counter and regenerate its binding                    |
| `setup:local`, `setup:devnet` | Create a fresh deployment and environment                   |
| `typecheck`, `test`, `build`  | Check types, tests, and production bundle                   |
| `test:setup:integration`      | Verify setup and lost-response recovery on an isolated node |
| `start`                       | Serve the production bundle; `PORT` defaults to 3000        |

Both setup commands use `scripts/index.ts`. The selected network only changes
the default RPC URL and output file; the deployment flow is the same.
For Devnet, run `setup:devnet`. It defaults to `https://rpc.thruput.network`.
Use `THRUPUT_RPC_URL` to override the endpoint, or `THRUPUT_NETWORK_ID` to pin
its expected base58 network hash. Network discovery and optional manifest checks
work the same way for both commands.
It writes `.env.devnet`; select it with `dev -- --mode devnet` or supply its
values to the production server. Environment files contain private signer
material and are ignored by Git. See [`.env.example`](.env.example).

Railway uses `apps/counter/railway.json` and the root npm workspace. No database
is required. Public config arrives at `/api/config`; configuration changes need
a server restart and page reload, not a bundle rebuild. `/api/prepare` restricts
signatures to counter increments/decrements; `/thruput-rpc` validates submissions
against that policy. `/healthz` checks server configuration readiness.

## Checks

Root `npm run test:counter` checks an isolated node and real browser input after
the artifact and app are built. See
[checks and prerequisites](../../scripts/README.md#checks).

`test:setup:integration` needs Linux and CLI 0.50.0-rc.1 or newer, and uses
`thruput` from `PATH`. Run `generate:contracts` first. It tests local and devnet setup modes against an
isolated local node, and preserves an existing environment on failure. When a
deployment's send response is lost, setup observes it without another
submission, and reconciliation finds the same transaction. It does not qualify the
hosted devnet endpoint.
