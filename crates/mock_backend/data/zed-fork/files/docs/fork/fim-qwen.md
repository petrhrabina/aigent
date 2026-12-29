---
title: FIM Context for Qwen - Zed fork
description: Edit prediction with prompt_format qwen sends a repo-level FIM prompt.
---

# FIM Context for Qwen

Edit prediction with `prompt_format: "qwen"` sends a repo-level Qwen2.5-Coder FIM prompt. The upstream FIM prompt has only 512 tokens, without edit history and related files, so suggestions were bad.

## Prompt {#prompt}

- The prompt contains the worktree name, related files, the edit history and the cursor context.
- The cursor context has a budget of 1536 tokens. The suffix is the rest of the cursor line and the next 10 lines. The prefix gets full lines above the cursor from the remaining budget.
- The blocks go from the most stable block, so the server can reuse its prompt cache.
- File paths are relative to the worktree.
- Other FIM formats keep the upstream prompt.

## Code {#code}

- `crates/edit_prediction/src/fork_fim.rs`
- Hooks: `git grep -n "// fork: FIM context"`.

## Tests {#tests}

`fork_fim_tests.rs` checks the prompt and the request against a fake server.
