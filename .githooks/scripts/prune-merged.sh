#!/bin/sh
# Removes the local branches that are merged into main, with their worktrees.
#
# GitHub merges by rebase, so the commits are in main under other hashes: a branch is merged when main has the same
# change for each of its commits. A branch without a commit of its own stays, somebody has just made it. A worktree with
# changes or untracked files stays, and its branch with it.
set -eu

note() { echo "prune-merged: $*" >&2; }

main=origin/main
git rev-parse -q --verify "$main" >/dev/null || main=main
current=$(git symbolic-ref -q --short HEAD || true)
first_worktree=$(git worktree list --porcelain | awk '/^worktree / { print substr($0, 10); exit }')

git for-each-ref --format='%(objectname) %(refname:short)' refs/heads | while read -r oid branch; do
    if [ "$branch" = "$current" ] || [ "$branch" = main ]; then continue; fi
    if git merge-base --is-ancestor "$oid" "$main"; then
        # On the first line of main's history it is no merge, only the place where the branch starts.
        ! git rev-list --first-parent "$main" | grep -x "$oid" >/dev/null || continue
    elif git cherry "$main" "$oid" | grep '^+' >/dev/null; then
        continue
    fi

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
