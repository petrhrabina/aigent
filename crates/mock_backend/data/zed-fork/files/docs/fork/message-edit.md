---
title: Message Edit (Rewind) - Zed fork
description: The user can edit and resend an old message to Claude Agent; Claude forgets the later turns.
---

# Message Edit (Rewind)

The user can edit an old message in a Claude Agent thread and send it again. Claude forgets the turns after that message. The edit works in a live thread and in a reopened thread.

## Limits {#limits}

- The rewind restores only the conversation, not the files. The SDK `rewindFiles` does not cover changes from Bash and overwrites manual edits.
- The first message stays read-only, because the adapter has no rewind point before it.
- Message edit works only on ACP v2 and only with the [fork adapter](./claude-adapter.md).
- Other agents keep the upstream behavior.

## Protocol {#protocol}

1. The client declares `_meta["zed-fork"].sessionRewind` in `initialize`.
2. The adapter sends `cursor_update` with `before:<id>` and `_meta["zed-fork"].rewind`. The flag is false for cursors before a compaction.
3. The edit sends `_session/rewind`. A running turn is cancelled first. A busy answer is retried up to 20 times.
4. When the adapter refuses the rewind, the thread shows a notice.

## Code {#code}

- `crates/agent_servers/src/acp/v2/message_edit.rs`: client side of the rewind.
- `crates/acp_thread/src/message_edit.rs`: a user message takes its agent id from its cursor.
- Adapter: `sidecar/src/v2/rewind.ts`.
- Hooks: `git grep -n "// fork: message edit"`.

## Tests {#tests}

Tests in `v2/message_edit.rs` use the fake v2 agent and cover both orders of user message, cursor and prompt answer. Tests in `acp_thread` check the id adoption. The adapter has its own vitest tests.
