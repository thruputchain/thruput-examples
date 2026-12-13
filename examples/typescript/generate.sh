#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"
cli="${THRUPUT_CLI:-thruput}"
bash scripts/check-thruput-version.sh "$("$cli" --version)" 0.49.1
for package in counter erc20 permit-wallet; do
  "$cli" build -p "$package" -- --locked
done

# The published client includes the ERC20 binding. We only need its artifact.
mkdir -p examples/typescript/generated
"$cli" codegen ts target/thruput/counter.spec.xdr \
  --output examples/typescript/generated/counter.ts
"$cli" codegen ts target/thruput/permit_wallet.spec.xdr \
  --output examples/typescript/generated/permit_wallet.ts
npx --no-install prettier --write examples/typescript/generated
