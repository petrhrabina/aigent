#!/bin/sh
# Runs a command that builds or tests, only one at a time over the main folder and all worktrees:
# more of them share the cores and all take longer. The others wait for their turn.
#
#   sh .githooks/scripts/one-build.sh cargo check --profile checks -p document
#
# The hooks use it too. What such a command runs does not wait for itself. When the disk is nearly
# full, the build of this folder is cleaned first, see sweep-build.sh.
set -eu

[ -z "${AIGENT_BUILDS:-}" ] || exec "$@"
# Linux has no lockf: that is GitHub, where nothing else builds.
command -v lockf >/dev/null || exec "$@"
# Not in target/: `cargo clean` would delete it under the one who holds it, and let another one in.
lock=$(git rev-parse --path-format=absolute --git-common-dir)/one-build.lock
sweep=$(dirname "$0")/sweep-build.sh
# shellcheck disable=SC2016
AIGENT_BUILDS=1 exec lockf -k "$lock" sh -c '
    sh "$0" low || echo "one-build: target/ was not cleaned" >&2
    exec "$@"' "$sweep" "$@"
