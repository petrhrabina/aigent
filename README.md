# Aigent

<p align="center">
  <img src="assets/images/logo.png" width=200 height=200/>
</p>

<h3 align="center">Agentic Code Editor</h3>

Aigent is a code editor for macOS with terminals, git worktrees, conversations with Claude Code and workflows of agents.
It is written in Rust, its window is in gpui-kit. It includes [code from Lapce](#license-and-attribution).

## Structure

- `crates/` is the application, divided by its parts: [the map of the crates](docs/architecture/crates.md), [the rules and terms](docs/architecture/overview.md).
- `sidecar/claude/` is the program over the Claude Agent SDK that a crate carries inside: [its API and protocol](sidecar/claude/README.md).
- `defaults/` has the default settings and keys, those of the user are in `~/.aigent`: [how to write them](docs/products/settings.md).
- `sidecar/hooks/` has the hooks of Claude Code and the steps that lead a change to `main`: [the way to main](docs/ci/ci.md).
- `ci.taskfile.yml` has the steps that the tasks are made of, `xtask/` is the tool that checks how the crates are built.
- `docs/architecture/` is about the project and its code: also [how it runs and where its data are](docs/architecture/runtime.md),
  [how the code is written](docs/architecture/code.md) and [the tests and CI](docs/architecture/testing.md).
- `docs/products/` has a file for each thing that Aigent offers, such as [the terminal](docs/products/terminal.md), [the editor](docs/products/editor.md),
  [pages](docs/products/pages.md) or [workflows](docs/products/workflows.md): what it does, how it works inside and its crates.

## Start

1. Install [Rust](https://rustup.rs/), the Command Line Tools of Xcode, [Task](https://taskfile.dev/) and [Bun](https://bun.sh/).
2. Run the task `setup` once after cloning: it turns the git hooks on and installs the tools of the checks.
3. Run the task `dev`. Before `cargo` by hand, run `sidecar` and `ghostty`: nothing compiles without them.

The same step by step, with the commands, is in the guide to [building from source](docs/architecture/building-from-source.md).

## Rules

- Write the code and its comments in English. The user sees the name Aigent, a new environment variable starts with `AIGENT_`.
- Confirm a bug by a test that fails because of it, then repair the code. Name the test in the commit.
- Do not hide errors: no `.ok()` and no `unwrap_or_default()` over a `Result` without a record of the error.
- Copy no code from Zed and no scripts from the application Ghostty, they are under GPL.
- Every change goes [the way to main](docs/ci/ci.md): by `task commit` with a plan, by `task push` without one.
- The repository is public: nothing private in a plan, a commit or the code.
- Agents write to git and GitHub only by `.githooks/scripts/as-claude.sh`, and a comment only when the user asks for it.
- Compile and test by the tasks, or by `.githooks/scripts/one-build.sh`: only one build runs at a time.
- Only the user starts `maintenance`, `release`, the workflows on GitHub and the paid `sidecar:claude:e2e`,
  `sidecar:claude:chat`, `sidecar:claude:workflow`.

## License and attribution

Aigent is licensed under the [Apache License 2.0](LICENSE).

It includes modified code from [Lapce](https://github.com/lapce/lapce), by Dongdong Zhou and the Lapce contributors, under the same license:
  - `buffer`: the text of a file and its saving.
  - `lsp` and `plugin`: the language servers and the plugins that start them, with the plugins for their tests.
