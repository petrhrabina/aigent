---
title: Toolbar Below the Agent Input - Zed fork
description: Mode, model, effort and options are in one bar below the agent input.
---

# Toolbar Below the Agent Input

The bar below the agent input has Mode on the left, and Model, Effort and Agent Options on the right, before Send. The Follow and Fast mode buttons are hidden.

## Behavior {#behavior}

- Speed and Fast mode move into Agent Options.
- Effort keeps the light bulb icon.
- Menus on the left open to the right. Menus on the right open to the left.
- Upstream tests do not set the fork flag, so they see the upstream toolbar.

## Code {#code}

- `crates/agent_ui/src/fork_input_toolbar.rs`: the global flag.
- `crates/agent_ui/src/config_options/fork_toolbar.rs`: the layout. It is a child module, so it can read the private selectors.
- Hooks: `git grep -n "// fork: input toolbar"`.

## Tests {#tests}

Tests in `config_options/tests/fork_toolbar.rs` check the order. Tests in `fork_input_toolbar.rs` check the flag.
