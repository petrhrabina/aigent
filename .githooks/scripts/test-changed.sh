#!/bin/sh
# Tests what a commit can break: the crates that it changes and all that stand on them. A commit
# without code tests nothing. All tests and examples are compiled, so a crate that no longer
# compiles is found too.
#
# It looks at the files of the folder against the last commit, not at the index. In a merge those
# are all changes of the merged branch.
set -eu

changed=$(git diff --name-only HEAD && git ls-files --others --exclude-standard)
is_changed() { printf '%s\n' "$changed" | grep -qE "$1"; }

filter=
if ! is_changed '^(Cargo\.(toml|lock)$|\.cargo/|\.config/nextest\.toml$|defaults/|extra/|icons/)'; then
    crates=$(printf '%s\n' "$changed" | grep -v '\.md$' | sed -nE 's#^crates/([^/]+)/.*#\1#p' | sort -u)
    for name in $crates; do
        filter="$filter + rdeps(=$name)"
    done
    if is_changed '^sidecar/(crate/|src/|package\.json$|bun\.lock$)'; then
        filter="$filter + rdeps(=claude-agent)"
    fi
    if [ -z "$filter" ]; then
        echo "test-changed: no code has changed, no tests" >&2
        exit 0
    fi
fi

set -- cargo nextest run --cargo-profile checks --workspace \
    --status-level fail --final-status-level fail --show-progress none
[ -z "$filter" ] || set -- "$@" -E "${filter# + }" --no-tests pass
exec "$@"
