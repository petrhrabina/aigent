#!/bin/sh
# Runs a command that builds or tests, only one at a time over the main folder and all worktrees:
# more of them share the cores and all take longer. The others wait for their turn.
#
#   sh .githooks/scripts/one-build.sh cargo check --profile ci -p document
#
# The hooks use it too. What such a command runs does not wait for itself.
set -eu

[ -z "${AIGENT_BUILDS:-}" ] || exec "$@"
main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
mkdir -p "$main/target"
AIGENT_BUILDS=1 exec lockf -k "$main/target/one-build.lock" "$@"
