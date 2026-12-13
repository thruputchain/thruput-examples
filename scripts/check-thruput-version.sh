#!/usr/bin/env bash

set -euo pipefail

# Byte-wise, locale-independent string comparison below.
export LC_ALL=C

cli_version="${1:?Pass the output of thruput --version}"
minimum="${2:-0.49.0}"
if [[ ! "$minimum" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  printf 'Expected a stable minimum CLI version; found %s.\n' "$minimum" >&2
  exit 1
fi
IFS=. read -r min_major min_minor min_patch <<< "$minimum"
version_pattern='^thruput (0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-([0-9A-Za-z-]+\.)*[0-9A-Za-z-]+)?(\+([0-9A-Za-z-]+\.)*[0-9A-Za-z-]+)?($|[[:space:]].*)'

if [[ "$cli_version" =~ $version_pattern ]]; then
  major="${BASH_REMATCH[1]}"
  minor="${BASH_REMATCH[2]}"
  patch="${BASH_REMATCH[3]}"
  prerelease="${BASH_REMATCH[4]}"

  # A prerelease of the minimum version sorts below its stable release.
  if (( major > min_major || (major == min_major && minor > min_minor) ||
        (major == min_major && minor == min_minor && patch > min_patch) )) \
    || [[ "$major.$minor.$patch" == "$minimum" && -z "$prerelease" ]]; then
    exit 0
  fi
fi

printf 'Thruput CLI %s or newer is required; found %s.\n' "$minimum" "$cli_version" >&2
exit 1
