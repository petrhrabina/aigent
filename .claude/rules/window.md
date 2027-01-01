---
paths:
  - "crates/window/src/**/*.rs"
---

- Metoda pro akci uživatele je u své části a začíná `self.note(…)`, aby akce byla v deníku problémů.
- Co zavírá záložku, workspace, worktree nebo okno, jde přes `WindowState::leave`: zeptá se na neuložené soubory i běžící práci.
- Co se týká všech otevřených souborů, prochází `Data::desks`, `WindowState` ukazuje jen workspace na očích.
- Co má přežít restart, patří do `Layout` v `crates/window/src/layout.rs`, uloží se samo.
