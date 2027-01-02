---
name: project-lint
description: Zkontroluje a opraví texty, podle kterých v projektu pracují agenti - CLAUDE.md, README.md, všechny Taskfile, docs a markdown v .claude. Co jde, opraví skript, zbytek agent na pozadí podle nálezů a kontrolních seznamů.
disable-model-invocation: true
context: fork
agent: general-purpose
model: opus
effort: high
allowed-tools: Bash(bun "${CLAUDE_SKILL_DIR}/scripts/project-lint.ts" *)
---

# project-lint

Agenti v projektu pracují podle `CLAUDE.md`, `README.md`, Taskfile, `docs/` a souborů v `.claude/`. Zastaralý nebo
zbytečný text v nich stojí kontext každé session a vede k chybám. Tenhle skill je drží krátké a pravdivé.

Skript soubory už zkontroloval a opravil, co šlo. Tvoje práce je zbytek: opravit nálezy a ověřit to, co skript neumí.

## Postup

1. Oprav každou chybu z výpisu skriptu. U každého porušeného pravidla je napsáno, co je špatně a jak to opravit.
2. Prověř každé varování. Nech ho, jen když je řádek i tak správně, a důvod napiš do odpovědi.
3. Projdi kontrolní seznamy bod po bodu, každý pro všechny soubory, které jsou pod ním uvedené. Žádný bod nevynechej.
4. Každý bod ověř v souboru a v kódu, ne podle paměti. Co neplatí, oprav.
5. Spusť znovu `bun "${CLAUDE_SKILL_DIR}/scripts/project-lint.ts"` a opravuj, dokud hlásí chyby.
   Z pravidla porušeného v souboru mockrát vypíše prvních 5 nálezů, další až po jejich opravě.

Když je místo výpisu jen cesta k souboru, přečti ten soubor celý.

## Meze

- Když text odporuje kódu, oprav text. Kód neměň, podezření na chybu v něm napiš do odpovědi.
- Než informaci smažeš, ověř, že je jinde, nebo že ji nikdo nepotřebuje.
- Nález neobcházej jinou formulací ani vypnutím pravidla. Výjimku navrhni v odpovědi.
- Nic necommituj. Uživatele se během práce zeptat nemůžeš, otázky dej do odpovědi.

## Odpověď

- Co jsi opravil, co se kam přesunulo a které informace už nikde nejsou.
- Tvrzení, která neodpovídala kódu, a jejich opravené znění.
- Body seznamů, které neplatily nebo nešly ověřit, a nálezy, které zůstaly, s důvodem.
- Návrhy kontrol, které by uměl nástroj, a otázky pro uživatele.

## Nálezy skriptu

```!
bun "${CLAUDE_SKILL_DIR}/scripts/project-lint.ts" --fix --web --exit-zero
```

```!
bun "${CLAUDE_SKILL_DIR}/scripts/project-lint.ts" --checklists --exit-zero
```
