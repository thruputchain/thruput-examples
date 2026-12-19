#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
check="$script_dir/check-thruput-version.sh"

expect_accept() {
  local minimum="$1" version
  shift
  for version in "$@"; do
    if ! bash "$check" "$version" ${minimum:+"$minimum"}; then
      printf 'Expected acceptance with minimum %s: %s\n' "${minimum:-default}" "$version" >&2
      exit 1
    fi
  done
}

expect_reject() {
  local minimum="$1" shown="$2" version output
  shift 2
  for version in "$@"; do
    if output="$(bash "$check" "$version" ${minimum:+"$minimum"} 2>&1)"; then
      printf 'Expected rejection with minimum %s: %s\n' "${minimum:-default}" "$version" >&2
      exit 1
    fi
    if [[ "$output" != "Thruput CLI $shown or newer is required; found $version." ]]; then
      printf 'Unexpected message for %s: %s\n' "$version" "$output" >&2
      exit 1
    fi
  done
}

# The default minimum is the first CLI that reads contracts built with SDK 0.68.
expect_accept '' \
  'thruput 0.50.0-rc.1 (commit unavailable)' \
  'thruput 0.50.0-rc.1+build.1' \
  'thruput 0.50.0-rc.2' \
  'thruput 0.50.0-rc.10' \
  'thruput 0.50.0-rc.1.1' \
  'thruput 0.50.0-rc.1-hotfix' \
  'thruput 0.50.0' \
  'thruput 0.50.0+build.1' \
  'thruput 0.50.1-rc.1+build.42 (commit abc123)' \
  'thruput 0.51.0-pre.1' \
  'thruput 1.0.0-rc.1' \
  'thruput 1.0.0' \
  'thruput 2.0.0'

expect_reject '' 0.50.0-rc.1 \
  'thruput 0.14.0' \
  'thruput 0.22.0-rc.1' \
  'thruput 0.32.1-pre.2+build.1' \
  'thruput 0.48.1' \
  'thruput 0.49.0' \
  'thruput 0.49.1' \
  'thruput 0.49.9-rc.1' \
  'thruput 0.50.0-rc.0' \
  'thruput 0.50.0-rc' \
  'thruput 0.50.0-pre.1' \
  'thruput 0.50.0-beta.3' \
  'thruput 0.50.0-1' \
  'thruput 0.16' \
  'thruput 0.16.0rc.1' \
  'thruput 0.16.0-' \
  'thruput 0.16.0+' \
  'thruput 0.16.0-rc..1' \
  'thruput 0.016.0' \
  'groundhog 0.50.0' \
  'another-cli 0.50.0' \
  'invalid'

# A stable minimum rejects every prerelease of its own version.
expect_accept 0.49.1 'thruput 0.49.1 (commit e68283df)' 'thruput 0.50.0-rc.1'
expect_reject 0.49.1 0.49.1 'thruput 0.49.0' 'thruput 0.49.1-rc.1'

# Malformed minimums are refused.
for minimum in 0.50 0.50.0- 0.050.0 v0.50.0 0.50.0+build.1; do
  if output="$(bash "$check" 'thruput 1.0.0' "$minimum" 2>&1)"; then
    printf 'Expected rejection of minimum: %s\n' "$minimum" >&2
    exit 1
  fi
  [[ "$output" == "Expected a minimum CLI version such as 0.50.0 or 0.50.0-rc.1; found $minimum." ]]
done

printf 'Thruput CLI version checks passed.\n'
