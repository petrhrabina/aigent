# Aigent

<p align="center">
  <img src="extra/images/logo.png" width=200 height=200/>
</p>

<h3 align="center">Agentic Code Editor</h3>

**Aigent is a fork of [Lapce](https://github.com/lapce/lapce).** It is a code editor for macOS with terminals, git worktrees,
conversations with Claude Code and workflows of agents. It is written in Rust, its window is in gpui-kit.

## Structure

- `crates/` is the application, divided by its parts: [the map of the crates](docs/crates.md), [the rules and terms](docs/architecture.md).
- `claude_agent/` is the program over the Claude Agent SDK that a crate carries inside: [its API and protocol](claude_agent/README.md).
- `defaults/` has the default settings and keys, those of the user are in `~/.aigent`: [how to write them](docs/settings.md).
- `taskfiles/` has the tasks by their topic, `xtask/` is the tool that checks how the crates are built.
- More is in the documents on [tests and CI](docs/testing.md), [pages](docs/pages.md), [workflows](docs/workflows.md)
  and [why it is so](docs/decisions.md).

## Start

1. Install [Rust](https://rustup.rs/), the Command Line Tools of Xcode, [Task](https://taskfile.dev/) and [Bun](https://bun.sh/).
2. Run the task `repo:setup` once after cloning, and `repo:setup:tools` for the tools of the checks.
3. Run the task `run`. Before `cargo` by hand, run `claude_agent:build` and `ghostty:library`: nothing compiles without them.

The same step by step, with the commands, is in the guide to [building from source](docs/building-from-source.md).

## Rules

- Write the code and its comments in English. The user sees the name Aigent, a new environment variable starts with `AIGENT_`.
- Confirm a bug by a test that fails because of it, then repair the code. Name the test in the commit.
- Do not hide errors: no `.ok()` and no `unwrap_or_default()` over a `Result` without a record of the error.
- Copy no code from Zed and no scripts from the application Ghostty, they are under GPL.
- Work in a new branch from `main` with a draft pull request, its description is the plan. Nobody pushes to `main`. The repository is public: nothing private.
- Commit and push each finished part. Nothing is rewritten in the branch: no rebase, no force push. `main` comes in by a merge.
- With each push look whether the last CI run of the pull request has failed. If so, repair it at once.
- Only the user marks the pull request as ready, after trying it out. It then merges into `main` by itself once CI passes.
- Agents commit, push and use `gh` only by `.githooks/scripts/as-claude.sh`, and write a comment only when the user asks for it.
- Never skip the git hooks.
- Run locally only Clippy of the crates you change and chosen tests, one build at a time by `.githooks/scripts/one-build.sh`.
- CI does not build the crate `app`: who changes it runs its Clippy.
- Only the user starts `checks:build`, `test:mutants:wave` and the paid `claude_agent:e2e`, `claude_agent:chat`, `claude_agent:workflow`.
- Run `checks:full` only after a large piece of work, for a plan in its middle and at its end.
- Work in the main folder, without a worktree. A plan from plan mode is written by one background agent, part after part.
- That agent gets only the parts and files it needs and does not commit. The main session reviews, measures and commits.
