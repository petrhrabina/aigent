---
title: Test Support - Zed fork
description: Visual tests and ACP notification builders of the fork.
---

# Test Support

The fork has its own visual tests and helpers that build ACP notifications. See the Tests section of `CLAUDE.md` for the rules.

## Visual Tests {#visual-tests}

`crates/zed/src/visual_tests_fork.rs` holds the visual tests of the fork. The upstream runner calls it with one hook.

- `task test:visual` writes PNG files to `target/visual_tests/`.
- `VISUAL_TEST_FILTER=<part of name>` runs only the fork tests with that name.
- `UPDATE_BASELINE=1` overwrites the baselines. The baselines are local only.
- The test windows are on no screen, thus GPUI always renders them at scale 2. The settings windows are the exception: they use the scale of the monitor.
- `task docs:images` runs the visual tests and copies the images that `docs/fork/*.md` links to into `docs/fork/images/`. After a deliberate UI change, run `UPDATE_BASELINE=1 task docs:images`.

## ACP Builders {#acp-builders}

- `crates/agent_ui/src/fork_test_support.rs` builds ACP notifications: subagents, `ShellCommand` with its three stages, and `report_idle`. Apply each notification in its own `update`.
- `crates/agent_servers/src/acp/v2/fork_test_support.rs` has a fake ACP v2 agent that connects to a real `AcpV2Connection`.

## Code {#code}

Hooks: `git grep -n "// fork: visual tests of the fork's own UI\|// fork: v2 test support"`.
