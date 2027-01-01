---
paths:
  - "crates/workbench/src/**/*.rs"
  - "defaults/keymap.toml"
---

- Nový příkaz má řádek v `commands()` v `crates/workbench/src/actions.rs` a obsluhu ve `Workbench::with_actions`.
- Příkaz editoru patří do `crates/workbench/src/editor.rs`.
- Kdy příkaz nemá co dělat, řekni v `is_offered`: zmizí z palety a jeho klávesa nic neudělá.
- Klávesu příkazu zapiš do `defaults/keymap.toml`, v kódu ji nevaž.
