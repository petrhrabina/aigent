# Documentation for work on this codebase

This directory has only the docs that are necessary to maintain and build the fork. The upstream user docs are at https://zed.dev/docs.

## Architecture

- [Overview of the main crates](./development.md): also keychain access and performance measurements.
- [Glossary](./development/glossary.md): terms of GPUI, the UI, the editor and the debugger.
- [Sandbox](./../crates/sandbox/README.md) and [Linux sandbox](./../crates/sandbox_linux/DESIGN.md)
- [Breakpoints](./../crates/dap/docs/breakpoints.md)

## Conventions

- [Rust, GPUI and test conventions](./conventions.md): the upstream `AGENTS.md`. The root `CLAUDE.md` imports it.
- [Custom lints](./../tooling/lints/README.md)
- [Icons](./../crates/icons/README.md)
- [UI/UX checklist](./development/ui-checklist.md)
- [Feature process](./development/feature-process.md): section 3 lists the parts that a new feature can affect.

## Build and debugging

- [Build on macOS](./development/macos.md)
- [Debugger](./development/debuggers.md)
- [Crashes](./development/debugging-crashes.md)

## Fork features


- [Weekly quota ring](./fork/weekly-quota-ring.md): The agent panel shows a ring with the weekly limit (or the monthly spend) of the thread's Claude account; an API key account shows the session spend instead.
- [Context bar](./fork/context-bar.md): A bar above the agent input shows used tokens of the context window.
- [Fold of large files in diffs](./fork/large-diff-fold.md): A diff opens a very large file folded.
- [Diff stat in the title bar](./fork/diff-stat.md): The title bar shows `+added -removed` lines of uncommitted changes.
- [Message edit (rewind)](./fork/message-edit.md): The user can edit and resend a message to Claude Agent; Claude forgets the later turns.
- [Claude adapter selection](./fork/claude-adapter.md): Zed starts the fork adapter instead of the registry adapter.
- [Agent profiles](./fork/agent-profiles.md): One registry agent with other `env` (Claude Agent FTMO); the new-thread menu lists only external agents.
- [System prompt file](./fork/system-prompt-file.md): `ZED_CLAUDE_SYSTEM_PROMPT_FILE` in the agent `env` adds the text of a file to Claude's system prompt in Zed.
- [One-line shell command](./fork/one-line-command.md): A finished shell command of the agent takes one line.
- [Yes, No and Cancel in permission requests](./fork/permission-actions.md): A permission request of Claude Agent shows only Yes, No and Cancel in a row on the right.
- [Subagent report in its card only](./fork/subagent-handback.md): The report of a subagent shows only in its card.
- [Fold of agent steps](./fork/turn-fold.md): A finished turn shows only the user message and the last agent message.
- [Smooth scroll of an answer](./fork/smooth-tail.md): The conversation glides to its new end while the agent answers.
- [Background bar](./fork/background-bar.md): A bar above the plan shows background work.
- [Project tree in the sidebar](./fork/sidebar-project-tree.md): The threads sidebar shows threads, the project tree, or both.
- [Toolbar below the agent input](./fork/input-toolbar.md): Mode, model, effort and options are in one bar below the agent input.
- [Stable build, ACP v2 for all](./fork/stable-build.md): `task install` builds a signed stable `Zed.app`; every build uses ACP v2.
- [Fork theme tokens](./fork/theme-tokens.md): Themes and `theme_overrides` can set fork colors.
- [FIM context for Qwen](./fork/fim-qwen.md): Edit prediction with `prompt_format: "qwen"` sends a repo-level FIM prompt.
- [Agent status in window tabs](./fork/window-agent-status.md): A window tab shows the most severe agent status of its project; waiting and failed threads pulse in the sidebar.
- [Inline HTML in the Markdown preview](./fork/markdown-inline-html.md): The preview shows `<kbd>`, `<mark>`, `<sub>`, `<sup>` and other inline tags.
- [File names and highlighted lines of code blocks](./fork/markdown-code-metadata.md): A code block shows `[file]` and `{1-3}` from its info string.
- [Collapsible sections in the Markdown preview](./fork/markdown-details.md): The preview folds `<details>` sections.
- [Test support](./fork/test-support.md): Visual tests and ACP notification builders of the fork.
