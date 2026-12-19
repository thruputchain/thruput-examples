#!/usr/bin/env bash

set -euo pipefail

# Byte-wise, locale-independent string comparison below.
export LC_ALL=C

cli_version="${1:?Pass the output of thruput --version}"
minimum="${2:-0.50.0-rc.1}"

number='(0|[1-9][0-9]*)'
identifiers='[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*'
if [[ ! "$minimum" =~ ^$number\.$number\.$number(-($identifiers))?$ ]]; then
  printf 'Expected a minimum CLI version such as 0.50.0 or 0.50.0-rc.1; found %s.\n' "$minimum" >&2
  exit 1
fi
min_major="${BASH_REMATCH[1]}"
min_minor="${BASH_REMATCH[2]}"
min_patch="${BASH_REMATCH[3]}"
min_prerelease="${BASH_REMATCH[5]}"

version_pattern="^thruput $number\\.$number\\.$number(-($identifiers))?(\\+$identifiers)?(\$|[[:space:]].*)"

# Compares two prerelease strings by SemVer precedence and prints -1, 0 or 1.
# An empty string is a release, which sorts above all of its prereleases.
compare_prerelease() {
  local a="$1" b="$2"
  if [[ "$a" == "$b" ]]; then echo 0; return; fi
  if [[ -z "$a" ]]; then echo 1; return; fi
  if [[ -z "$b" ]]; then echo -1; return; fi
  local -a left right
  IFS=. read -r -a left <<< "$a"
  IFS=. read -r -a right <<< "$b"
  local i x y
  for ((i = 0; i < ${#left[@]} && i < ${#right[@]}; i++)); do
    x="${left[i]}"
    y="${right[i]}"
    [[ "$x" == "$y" ]] && continue
    if [[ "$x" =~ ^[0-9]+$ && "$y" =~ ^[0-9]+$ ]]; then
      if ((10#$x < 10#$y)); then echo -1; else echo 1; fi
    elif [[ "$x" =~ ^[0-9]+$ ]]; then
      echo -1 # Numeric identifiers sort below alphanumeric ones.
    elif [[ "$y" =~ ^[0-9]+$ ]]; then
      echo 1
    elif [[ "$x" < "$y" ]]; then
      echo -1
    else
      echo 1
    fi
    return
  done
  # Equal so far: the longer list of identifiers sorts above.
  if ((${#left[@]} < ${#right[@]})); then echo -1; else echo 1; fi
}

if [[ "$cli_version" =~ $version_pattern ]]; then
  major="${BASH_REMATCH[1]}"
  minor="${BASH_REMATCH[2]}"
  patch="${BASH_REMATCH[3]}"
  prerelease="${BASH_REMATCH[5]}"

  if ((major != min_major)); then
    ((major > min_major)) && exit 0
  elif ((minor != min_minor)); then
    ((minor > min_minor)) && exit 0
  elif ((patch != min_patch)); then
    ((patch > min_patch)) && exit 0
  elif (($(compare_prerelease "$prerelease" "$min_prerelease") >= 0)); then
    exit 0
  fi
fi

printf 'Thruput CLI %s or newer is required; found %s.\n' "$minimum" "$cli_version" >&2
exit 1
