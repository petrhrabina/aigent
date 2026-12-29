---
title: Fork Theme Tokens - Zed fork
description: Themes and theme_overrides can set fork colors for the sidebar tree, the agent panel and messages.
---

# Fork Theme Tokens

Theme files and `theme_overrides` can set fork colors. The tokens use the JSON syntax of upstream tokens. Without a value, each agent token keeps the current color.

## Tokens {#tokens}

| Token | Sets | Default |
|---|---|---|
| `sidebar.project_tree.background` | Background of the project tree in the sidebar | `editor.background` |
| `agent.panel.background` | Background of the agent conversation | current color |
| `agent.user_message.background` | Background of the user message box | current color |
| `agent.user_message.border` | Border of the user message box | current color |
| `agent.user_message.foreground` | Text of user messages | current color |
| `agent.message.foreground` | Text of agent messages | current color |

An override of `panel.background` is not sufficient, because the sidebar, the tree and other panels share it.

## Example {#example}

```json
"theme_overrides": {
  "One Dark": {
    "sidebar.project_tree.background": "#1e2227",
    "agent.user_message.background": "#2c313a"
  }
}
```

## Code {#code}

- `fork_theme.rs` in `settings_content`, `theme`, `theme_settings` and `agent_ui`.
- `crates/project_panel/src/fork_theme_tokens.rs`, `crates/editor/src/element/fork_style.rs`.
- Hooks: `git grep -n "// fork: theme tokens"`.

## Tests {#tests}

Unit tests in five crates check the tokens, defaults and overrides.
