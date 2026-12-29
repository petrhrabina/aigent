---
title: System Prompt File for Claude Agent - Zed fork
description: ZED_CLAUDE_SYSTEM_PROMPT_FILE adds the text of a file to the system prompt of Claude Agent in Zed.
---

# System Prompt File for Claude Agent

The variable `ZED_CLAUDE_SYSTEM_PROMPT_FILE` in the `env` of Claude Agent names a file. Zed adds the text of the file to the system prompt of each new, resumed and forked thread. Rules for the Zed chat, for example callouts and mermaid diagrams, thus apply only in Zed, not in Claude Code in the terminal.

## Usage {#usage}

```json
"agent_servers": {
  "claude-acp": {
    "type": "registry",
    "env": { "ZED_CLAUDE_SYSTEM_PROMPT_FILE": "~/.config/zed/claude-system-prompt.md" }
  }
}
```

- Each profile (for example `claude-acp-ftmo`) has its own `env`, thus its own file or none.
- `~/` becomes the home directory.
- Zed reads the file when it opens a thread. An edit of the file applies to the next thread, without a restart.
- A missing or empty file adds nothing. A missing file logs a warning.
- Claude Code keeps the system prompt of a resumed thread until the next compaction.

## Behavior {#behavior}

Zed sends the text as ACP `systemPrompt` with mode `append` in `session/new`, `session/resume` and `session/fork`. The adapter adds it after the Claude Code preset (`sidecar/src/client-system-prompt.ts`). The text does not replace `CLAUDE.md`.

## Code {#code}

- `crates/agent_servers/src/fork_system_prompt.rs`
- Hooks: `git grep -n "// fork: system prompt file"`.

## Tests {#tests}

Unit tests check the file of each agent, a start without the variable, and a missing or empty file. The tests of the adapter check that `systemPrompt` with mode `append` reaches the Claude Code preset.
