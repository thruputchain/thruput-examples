#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"
cli="${THRUPUT_CLI:-thruput}"
target="${1-all}"
if [[ $# -gt 1 || ! "$target" =~ ^(counter|permit|all)$ ]]; then
  echo 'Usage: npm run examples:generate -- [counter|permit|all]' >&2
  exit 1
fi

minimum=0.49.0
if [[ "$target" != counter ]]; then
  minimum=0.49.1 # Generic SignedOp bindings.
fi
bash scripts/check-thruput-version.sh "$("$cli" --version)" "$minimum"
mkdir -p examples/typescript/generated

generate() {
  local output="examples/typescript/generated/$1.ts"
  "$cli" codegen ts "target/thruput/$1.spec.xdr" --output "$output"
  npx --no-install prettier --write "$output"
}

if [[ "$target" == counter || "$target" == all ]]; then
  "$cli" build -p counter -- --locked
  generate counter
fi
if [[ "$target" == permit || "$target" == all ]]; then
  # The published client includes the ERC20 binding. We only need its artifact.
  "$cli" build -p erc20 -- --locked
  "$cli" build -p permit-wallet -- --locked
  generate permit_wallet
fi
