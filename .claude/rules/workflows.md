---
paths:
  - "crates/{workflow,workflow_view}/src/**/*.rs"
  - "crates/window/src/workflows.rs"
---

- Běh v okně začni jen přes `WindowState::ask_to_start`, aby uživatel viděl nejvyšší cenu.
- Vstup ani výstup kroku nepiš do logu.
