---
paths:
  - ".claude/skills/*/SKILL.md"
---

- Hlavičku, proměnné a příkazy piš podle [dokumentace skillů](https://code.claude.com/docs/en/skills), nehádej je.
- V `SKILL.md` je jen důvod skillu, postup a co má agent vrátit. Jak skill upravovat, patří do `.claude/rules/`.
- Příkaz spouštěný při načtení musí skončit kódem 0, jinak se skill nenačte.
- Po úpravě pusť `.claude/skills/project-lint/scripts/project-lint.ts` přes `bun`, bez `--fix`.
