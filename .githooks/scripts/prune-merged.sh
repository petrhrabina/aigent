#!/bin/sh
# Removes the local branches that are merged into the local main, with their worktrees.
#
# A branch goes only when its tip is the commit that was merged, so nothing is lost. A worktree
# with changes or untracked files stays, and its branch with it.
set -eu

note() { echo "prune-merged: $*" >&2; }

current=$(git symbolic-ref -q --short HEAD || true)
first_worktree=$(git worktree list --porcelain | awk '/^worktree / { print substr($0, 10); exit }')

git for-each-ref --merged main --format='%(objectname) %(refname:short)' refs/heads | while read -r oid branch; do
    [ "$branch" != "$current" ] || continue
    # A tip on the first line of main's history is no merge: the branch has no commit of its
    # own, somebody has just made it.
    ! git rev-list --first-parent main | grep -x "$oid" >/dev/null || continue

    worktree=$(git worktree list --porcelain | awk -v ref="refs/heads/$branch" '
        /^worktree / { path = substr($0, 10) }
        $1 == "branch" && $2 == ref { print path }')
    if [ -n "$worktree" ]; then
        if [ "$worktree" = "$first_worktree" ]; then
            note "$branch is merged but checked out in $worktree: switch away to have it removed"
            continue
        fi
        if ! git worktree remove "$worktree"; then
            note "$branch is merged, its worktree $worktree has changes and stays"
            continue
        fi
        note "removed the worktree $worktree"
    fi
    git branch -q -D "$branch" && note "removed the merged branch $branch"
done
