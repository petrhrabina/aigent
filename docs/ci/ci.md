# The way to main

How a change gets into `main`. Hooks and tasks lead it and say what to do next, so this is only the whole picture.
What a task runs is in [Taskfile.yml](../../Taskfile.yml), its steps are in [ci.taskfile.yml](../../ci.taskfile.yml).

```mermaid
flowchart LR
  P[plan mode] -->|approved| D[draft]
  D --> C[commit]
  C -->|next section| C
  C -->|last section| U[push]
  B[work without a plan] -->|one commit| U
  U --> G[checks on GitHub]
  G -->|passed| M[main]
  G -->|failed| R[repair in its commit]
  R --> U
```

- **`main` gets only pull requests.** They merge by themselves once the checks pass, by rebase: the commits stay as they
  are. The pull request has no description, the plan and the commits say it all.
- **The agent goes the whole way alone.** The user approves the plan, no one confirms the push.

## With a plan

The usual way, for anything larger. One plan is one branch, one worktree and one pull request, and each of its sections
is one commit. Nothing is written twice: the names and the messages are taken from the plan.

```md
# Sidebar rail

## 1. sidebar: a rail of icons switches the panels

1. The rail has an icon for each panel.
   - The icons are in `assets/icons`.
2. A click on an icon opens its panel.

## 2. settings: the rail can be turned off

1. `sidebar.rail` hides the rail.
```

- The title names the branch `sidebar-rail` and the pull request.
- A section becomes the commit `sidebar: a rail of icons switches the panels` with both points in its message. The
  indented details are only for the work.
- The plan stays in `docs/plans/` and says later why the change was made. It may change during the work, except for the
  headings of committed sections: a commit is found by its heading.

After the approval the hook makes the branch and the worktree. The agent then runs `task commit` after each section, and
the last one is also pushed.

## Without a plan

For small work that the user watches over. The agent makes a branch and saves the work by `git commit` as often as it
needs. In the end it joins the commits into one that describes the whole change, and runs `task push`.

## What is checked when

| When | What | Why there |
| --- | --- | --- |
| each commit | format and the checks that compile nothing | it takes seconds |
| each section of a plan | also Clippy and the tests of the changed crates | each commit stays in `main` on its own |
| push | Clippy and the tests of all crates that the branch changed | only here is macOS checked, GitHub runs Linux |
| pull request | everything, in five jobs side by side | the merge waits for all of them |
| now and then | `task maintenance`, for hours | too expensive for each change, the user starts it |

## When a check fails

The agent that made the change repairs it in the same worktree. The repair goes into the commit that brought the
fault: `task commit SECTION=2` with a plan, `git commit --amend` and `task push` without one. What is merged already
is repaired by a new branch.

On GitHub the user can also start two workflows by hand: Review writes what Claude thinks of a pull request, Mutants
looks for code that no test guards.
