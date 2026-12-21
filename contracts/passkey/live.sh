#!/bin/bash

# Run the account on a live devnode: a passkey opens a session, and the
# session key's own transactions pay through the chain's signature check.
#
# Requires `thruput` (the CLI) on PATH and its devnode toolchain
# (`thruput toolchain install`). Set THRUPUT_DEVNODE_BINARY to use another
# hog-devnode.

set -euo pipefail
cd "$(dirname "$0")/../.." # the repository root

if [ -z "${NO_BUILD:-}" ]; then
    thruput build -p passkey
fi

THRUPUT_DEVNODE_BINARY="${THRUPUT_DEVNODE_BINARY:-$(thruput toolchain which)}"
export THRUPUT_DEVNODE_BINARY
THRUPUT_TESTKIT_ARTIFACT_ROOT="$(realpath target/thruput)"
export THRUPUT_TESTKIT_ARTIFACT_ROOT

cargo test -p passkey --locked \
    --test testkit_passkey \
    -- \
    --ignored --no-capture
