---
paths:
  - ".claude/skills/project-lint/scripts/**/*.ts"
---

- Kontrolu přidej nebo změň, jen když o ni uživatel požádá. Je to řádek v tabulce `RuleEntry` u svého druhu souboru.
- Použij hotové pravidlo ESLintu nebo pluginu, jinak `select`. Kód v `SKILL_CHECKS` a podobných je až poslední možnost.
- `what` říká, co je špatně a proč, `fix`, jak to opravit. Jiný návod agent nedostane.
- Kontrola se `select` nebo s vlastním kódem má případy pro `testRule`.
- `--fix` mění jen zápis. Příkazy, které Task z úloh sestaví, zůstanou stejné a smazaný komentář se vypíše.
