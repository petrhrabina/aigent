#!/bin/sh
# Removes the local branches that are merged, with their worktrees: into the local main, or by a
# pull request on GitHub.
#
# A branch goes only when its tip is the commit that was merged, so nothing is lost. A worktree
# with changes or untracked files stays, and its branch with it.
set -eu

note() { echo "prune-merged: $*" >&2; }

current=$(git symbolic-ref -q --short HEAD || true)
first_worktree=$(git worktree list --porcelain | awk '/^worktree / { print substr($0, 10); exit }')

{
    # A tip on the first line of main's history is no merge: the branch has no commit of its
    # own, somebody has just made it.
    git for-each-ref --merged main --format='%(objectname) %(refname:short)' refs/heads |
        while read -r oid branch; do
            git rev-list --first-parent main | grep -x "$oid" >/dev/null || echo "$oid $branch"
        done
    gh pr list --state merged --limit 200 --json headRefName,headRefOid \
        --jq '.[] | "\(.headRefOid) \(.headRefName)"' ||
        note "GitHub could not be asked for the merged pull requests"
} | while read -r oid branch; do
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
