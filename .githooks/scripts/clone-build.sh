#!/bin/sh
# Copies the builds of the first worktree into this one, which has none: `checks` for the checks and
# the tests, `fastdev` for `task run`.
#
# The copy is a clone: on APFS and on file systems with reflinks it takes seconds and no space
# until a file changes. Where a clone cannot be made, nothing is copied.
# Only for a worktree that has just been added: its sources are newer than the build, so cargo
# builds the workspace's own crates again. In an older one it could take the copies as they are,
# and those have the paths of the first worktree inside.
#
# Runs from .githooks/post-checkout, and from .claude/settings.json for the worktrees of Claude
# Code, which makes them without the hooks of git. Anywhere else it does nothing.
set -eu

note() { echo "clone-build: $*" >&2; }

here=$(git rev-parse --show-toplevel)
first=$(git worktree list --porcelain | awk '/^worktree / { print substr($0, 10); exit }')
[ "$first" != "$here" ] || exit 0
[ ! -e "$here/target" ] || exit 0
# Made more than two minutes ago: the folder of git for this worktree is as old as the worktree.
[ -n "$(find "$(git rev-parse --absolute-git-dir)/commondir" -mmin -2)" ] || exit 0

for profile in checks fastdev; do
    from=$first/target/$profile
    to=$here/target/$profile
    [ -d "$from" ] || continue
    mkdir -p "$here/target"
    if cp -cRp "$from" "$to" 2>/dev/null ||
        { rm -rf "$to" && cp -Rp --reflink=always "$from" "$to" 2>/dev/null; }; then
        note "cloned the build of $from"
    else
        rm -rf "$to"
        note "$from was not cloned: the first build of $profile here compiles everything"
    fi
done
