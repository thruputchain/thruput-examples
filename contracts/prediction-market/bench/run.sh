#!/usr/bin/env bash
set -euo pipefail

cargo test --locked -p prediction-market-batch --test compare -- --ignored --nocapture
thruput build -p erc20 -- -F metadata
thruput build -p prediction-market-batch
THRUPUT_TESTKIT_ARTIFACT_ROOT="$(realpath "${CARGO_TARGET_DIR:-target}/thruput")" \
THRUPUT_DEVNODE_BINARY="$(thruput toolchain which)" \
    cargo test --locked -p prediction-market-batch --test gas -- --ignored --nocapture
