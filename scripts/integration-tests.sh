#!/bin/bash

# Run integration (RPC-targeted) tests: ERC20's RPC tests, and Counter's and
# Passkey's live Testkit tests.
#
# Requires thruput-cli 0.50.0-rc.1 or newer and a compatible hog-devnode. Counter's
# test runs Testkit 0.50.0-rc.1, so it needs CLI 0.50.0-rc.1 exactly.

set -euo pipefail

itest_contracts=(erc20)

for pkg in "${itest_contracts[@]}"; do
    echo "::group::thruput test --integration -p $pkg"
    # Tests share one funded signing account and mutable native-token reserves.
    thruput test --integration -p "$pkg" -- --test-threads=1 || {
        printf "Integration test failed for contract %s\n" "$pkg"
        exit 1
    }
    echo "::endgroup::"
done

# Counter's live test is a Testkit test, not a `thruput test --integration` one.
echo "::group::contracts/counter-live/run.sh"
bash "$(dirname "$0")/../contracts/counter-live/run.sh"
echo "::endgroup::"

# Passkey's live test: a session key's transactions, through the chain's own
# signature check.
echo "::group::contracts/passkey/live.sh"
bash "$(dirname "$0")/../contracts/passkey/live.sh"
echo "::endgroup::"
