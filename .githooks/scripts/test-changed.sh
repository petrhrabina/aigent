#!/bin/sh
# The tests of the crates that a commit changes. What stands on them is not tested here: that it still
# compiles says clippy before this, and all tests run on GitHub.
#
# It looks at the files of the folder against the last commit, or the place where the branch left BASE, not at the index.
# In a merge those are all changes of the merged branch.
set -eu

changed=$(git diff --name-only "$(git merge-base "${BASE:-HEAD}" HEAD)" && git ls-files --others --exclude-standard)
crates=$(printf '%s\n' "$changed" | grep -v '\.md$' | sed -nE 's#^crates/([^/]+)/.*#\1#p' | sort -u)
is_changed() { printf '%s\n' "$changed" | grep -qE "$1"; }
# These are compiled into a crate, or its tests read them.
if is_changed '^(defaults|assets)/'; then crates="$crates settings workbench"; fi
# How soon a letter is seen after a key is tested over the whole window.
if is_changed '^crates/(terminal|terminal_view|pty)/'; then crates="$crates workbench"; fi
if is_changed '^sidecar/claude/(src/|package\.json$|bun\.lock$)'; then crates="$crates claude_agent"; fi

set --
for name in $crates; do
    # One that the commit deletes has no tests.
    if [ -f "crates/$name/Cargo.toml" ]; then set -- "$@" --package "$name"; fi
done
if [ $# -eq 0 ]; then
    echo "test-changed: no code has changed, no tests" >&2
    exit 0
fi
exec sh .githooks/scripts/one-build.sh cargo nextest run --cargo-profile checks "$@" --no-tests pass \
    --status-level fail --final-status-level fail --show-progress none
