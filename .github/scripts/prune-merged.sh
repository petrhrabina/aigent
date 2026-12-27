#!/bin/sh
# Removes the local branches whose pull request is merged, with their worktrees.
#
# A branch goes only when its tip is the commit that was merged, so nothing that was not in the
# pull request is lost. A worktree with changes or untracked files stays, and its branch with it.
# The branch of the remote is deleted by GitHub when the pull request merges.
set -eu

note() { echo "prune-merged: $*" >&2; }

if ! merged=$(gh pr list --state merged --limit 200 --json headRefName,headRefOid \
    --jq '.[] | "\(.headRefOid) \(.headRefName)"'); then
    note "GitHub could not be asked for the merged pull requests, nothing is removed"
    exit 0
fi

current=$(git symbolic-ref -q --short HEAD || true)
first_worktree=$(git worktree list --porcelain | awk '/^worktree / { print substr($0, 10); exit }')

echo "$merged" | while read -r oid branch; do
    [ -n "$branch" ] || continue
    [ "$branch" != "$current" ] || continue
    tip=$(git rev-parse -q --verify "refs/heads/$branch" 2>/dev/null) || continue
    [ "$tip" = "$oid" ] || continue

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
