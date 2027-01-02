---
paths:
  - "crates/*/Cargo.toml"
  - "xtask/*.txt"
---

- Než crate rozdělíš, podívej se na výstup `task analyze` (co ušetří překlad)
  a `cargo xtask exports` (co patří jinam).
- Do `xtask/baseline.txt` nic nepřidávej a čísla v `xtask/rebuilds.txt` nezvyšuj, změň závislosti.
