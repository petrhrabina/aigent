#!/usr/bin/env bash
# Runs cargo-mutants for one wave of .github/workflows/mutants.yml. What the wave decides is in wave.ts.
#
#   own 0/2 crates/a/src/b.rs…       a part of the mutants of these files, with the tests of their crate
#   above 0/3 missed.txt             a part of the listed mutants, with the tests of what stands on the crates
#   try missed.txt answer.json       the mutants that the answer calls caught, with only the tests it names
#   check missed.txt answer.json     first whether the whole answer holds, then the same as `try`
#
# The results are left in the folder WORK, of `own` and `above` in its missed.txt. BASE is the commit that the
# answer starts from, for `try` and `check`. It mutates the code in place and puts it back.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=${WORK:-${RUNNER_TEMP:-/tmp}/mutants-wave}
command=${1:?own, above, try or check}
shift
mkdir -p "$work"

# 2 says that some were missed, 3 that some never ended.
mutants() {
  cargo mutants --workspace --in-place --no-shuffle "$@" || case $? in 2 | 3) ;; *) exit 1 ;; esac
}

# Tries the mutants in the file $1 by the configuration $2. `--re` lets through every mutant that deletes a field,
# so all the others of the same files are given as caught before.
only() {
  local list=$1 config=$2 files=() file
  shift 2
  while read -r file; do files+=(--file "$file"); done < <(cut -d: -f1 "$list" | sort -u)
  rm -rf "$work/mutants.out" "$work/mutants.out.old"
  mkdir "$work/mutants.out"
  cargo mutants --workspace --list --config "$config" "${files[@]}" >"$work/all.txt"
  grep -vxFf "$list" "$work/all.txt" >"$work/mutants.out/caught.txt" || [ $? -eq 1 ]
  mutants --config "$config" "${files[@]}" --iterate --output "$work" "$@"
}

# Leaves what was missed in missed.txt and in the summary of the job.
report() {
  if [ -e "$work/mutants.out/missed.txt" ]; then
    cp "$work/mutants.out/missed.txt" "$work/missed.txt"
  else
    : >"$work/missed.txt"
  fi
  {
    echo "$1, missed: $(grep -c '' "$work/missed.txt" || true)"
    echo '```'
    cat "$work/missed.txt"
    echo '```'
  } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
}

# What Claude changed is compared with the code and the configuration he started from.
judge() {
  rm -rf "$work/base"
  mkdir "$work/base"
  git archive "${BASE:?}" | tar -x -C "$work/base"
  # An index of its own, so that new files count too and that of the author stays as it is.
  (
    export GIT_INDEX_FILE=$work/index
    git read-tree "$BASE"
    git add --all
    git -c core.quotePath=false diff --cached --name-only --no-renames "$BASE"
  ) >"$work/changed.txt"
  config=$work/base/.cargo/mutants.toml
  cargo mutants --workspace --list --dir "$work/base" --config "$config" >"$work/before.txt"
  cargo mutants --workspace --list --config "$config" >"$work/now.txt"
  cargo mutants --workspace --list >"$work/kept.txt"
  bun "$here/wave.ts" "$command" "$work" "$1" "$2"
}

seeds() {
  git ls-files --modified --others --exclude-standard -- '*.proptest-regressions'
}

# A mutant makes random tests write down inputs that are wrong for nobody else.
drop_seeds() {
  seeds | { grep -vxFf "$work/seeds.txt" || true; } | while read -r file; do
    git checkout --quiet -- "$file" 2>/dev/null || rm "$file"
  done
}

again() {
  local packages=() tested=() name
  if [ -s "$work/unmatched.txt" ]; then
    echo 'Not tried, the code has now more or fewer mutants of this name:'
    cat "$work/unmatched.txt"
  fi
  if [ ! -s "$work/packages.txt" ]; then
    echo 'No mutant is called caught.'
    return
  fi
  while read -r name; do
    packages+=(--package "$name")
    tested+=(--test-package "$name")
  done <"$work/packages.txt"

  # A test that fails without any mutant would seem to have noticed them all.
  cargo nextest run --cargo-profile checks "${packages[@]}" -E "$(cat "$work/filter.txt")" || {
    echo 'The named tests do not pass, or there are none of these names.' >&2
    exit 1
  }
  [ -s "$work/again.txt" ] || return 0

  seeds >"$work/seeds.txt"
  trap drop_seeds EXIT
  only "$work/again.txt" "$config" --baseline skip --timeout 300 "${tested[@]}" \
    -- --fail-fast -E "$(cat "$work/filter.txt")"
  # One that does not build any more needs no test.
  (cd "$work/mutants.out" && cat caught.txt timeout.txt unviable.txt) >"$work/noticed.txt"
  if grep -vxFf "$work/noticed.txt" "$work/again.txt" >"$work/missed.txt"; then
    echo 'None of the named tests catches:' >&2
    cat "$work/missed.txt" >&2
    exit 1
  fi
  echo 'The named tests catch every mutant that the answer calls caught.'
}

case $command in
  own)
    part=$1
    shift
    files=()
    for file in "$@"; do files+=(--file "$file"); done
    rm -rf "$work/mutants.out"
    mutants "${files[@]}" --shard "$part" --sharding round-robin --output "$work" -- --fail-fast --no-tests=pass
    report "Tests of the crate, part $part"
    ;;
  above)
    awk -v part="${1%/*}" -v parts="${1#*/}" '(NR - 1) % parts == part' "$2" >"$work/part.txt"
    # The time is given: cargo-mutants would measure only the tests of the crate itself.
    only "$work/part.txt" .cargo/mutants.toml --timeout 900 --test-package document,plugin,window,workbench \
      -- --fail-fast --no-tests=pass -E 'not test(/^(chance|sizes|properties)::/)'
    report "Tests of what stands on the crate, part $1"
    ;;
  try)
    judge "$1" "$2"
    again
    ;;
  check)
    judge "$1" "$2"
    cargo fmt --all --check
    again
    ;;
  *)
    echo "mutants-wave: nothing is called $command" >&2
    exit 1
    ;;
esac
