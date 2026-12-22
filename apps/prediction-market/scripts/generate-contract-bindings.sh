#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
cli="${THRUPUT_CLI:-thruput}"
bash scripts/check-thruput-version.sh "$("$cli" --version)"
"$cli" build -p prediction-market-batch -- --locked
dest=apps/prediction-market/src/contracts/generated
"$cli" codegen ts target/thruput/prediction_market_batch.spec.xdr -o "$dest/market.ts"
npx prettier --write "$dest/market.ts"
base64 < target/thruput/prediction_market_batch.rv32a | tr -d '\n' > "$dest/market.b64"
