#!/usr/bin/env bash
# Tries the mutants of the crate CRATE, the part PART of them, and lists what no test noticed. Only in the lines
# changed since BASE, when it is given. For .github/workflows/mutants-crate.yml.
set -euo pipefail

work="${RUNNER_TEMP:?}/mutants"
mkdir -p "$work"

chosen=(--package "$CRATE" --shard "$PART" --sharding round-robin)
if [ -n "$BASE" ]; then
  git diff --default-prefix "$BASE" HEAD >"$work/changes.diff"
  chosen+=(--in-diff "$work/changes.diff")
fi

# 2 says that some were missed, 3 that some never ended.
try() {
  cargo mutants --in-place --no-shuffle "$@" || case $? in 2 | 3) ;; *) exit 1 ;; esac
}

# The tests of the crate itself are fast and notice most of them.
try "${chosen[@]}" --output "$work/own" -- --fail-fast --no-tests=pass
missed="$work/own/mutants.out/missed.txt"

# The others can be noticed by the tests of what stands on the crate. How long those take is not measured, as
# cargo-mutants first runs only the tests of the crate itself.
if [ -s "$missed" ] && [ "$CRATE" != workbench ]; then
  # `--re` lets through every mutant that deletes a field, so all but the missed ones are given as caught before.
  mkdir -p "$work/above/mutants.out"
  cargo mutants --list --package "$CRATE" >"$work/all.txt"
  grep -vxFf "$missed" "$work/all.txt" >"$work/above/mutants.out/caught.txt" || [ $? -eq 1 ]
  try --package "$CRATE" --iterate --output "$work/above" --timeout 900 \
    --test-package document,plugin,window,workbench \
    -- --fail-fast --no-tests=pass -E 'not test(/^(chance|sizes|properties)::/)'
  missed="$work/above/mutants.out/missed.txt"
fi

if [ -e "$missed" ]; then
  echo "Missed in $CRATE, $PART:"
  tee -a "$GITHUB_STEP_SUMMARY" <"$missed"
fi
