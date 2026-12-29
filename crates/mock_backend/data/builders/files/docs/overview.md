---
title: Overview
description: 'Builders je centrální vývojový nástroj jednoho člověka: board úkolů, odpracovaný čas, fakturace a code review přes agenty.'
icon: compass
---

# Overview

## Co Builders umí

- Board srovnává moje úkoly z Asany s merge requesty z GitLabu.
- Timelogger počítá odpracovaný čas z ActivityWatch a kalendáře, posílá ho do timesheetu a připraví z něj fakturu.
- Workflow nechá agenty zjistit, co úkol řeší, a projít jeho merge request. Nálezy pak pošle do GitLabu jako koncepty komentářů.
- Raycast ukazuje služby, úlohy z Taskfile a nepřečtené zprávy v menu.
- [Bridge](bridge.md) pouští Claude Code pro panel agenta v Aigentu a staví mu stránky dokumentace.

## Z čeho se skládá

```mermaid
flowchart LR
  web["web/: web na 5198"] -- HTTP --> server["packages/server na 5601"]
  raycast["packages/raycast"] -- HTTP --> server
  aigent["Aigent"] -- stdio --> bridge["packages/bridge"]
  bridge --> platform
  server --> domains["domény: board, tracker, timesheet, invoice, review…"]
  domains --> platform["platforma: disk, síť, procesy, čas"]
  platform --> world["Asana, GitLab, Google, ActivityWatch, Claude"]
```

- Server je jediný proces, který zapisuje data. Web a Raycast s ním mluví jen přes [API](server/api.md).
- Bridge je samostatný proces pro každé okno Aigentu. Data serveru jen čte, a to pro stránky úkolů.
- Kód leží v [balíčcích](architecture/packages.md) `packages/{balíček}` a každý z nich pokrývá jednu oblast.
- Na disk, síť, procesy a čas se sahá jen přes [platformu](architecture/io.md).

## Jak se tu pracuje

- Dokumentace je zdroj pravdy. Když se mění záměr nebo pravidlo, uprav nejdřív ji a teprve potom kód.
- Pravidlo, které nehlídá `tsc`, lint ani test, neplatí. Přehled je v [Harness](harness.md).
- Práce je hotová, až projde `task check` a `task test`. Když kontrola neprojde, oprav kód a pravidlo nech být.
- Závislosti hlídá dependency-cruiser, zkopírovaný kód jscpd a nepoužitý kód knip. Všechny tři jsou v `task check`.
- Když je všechno v pořádku, kontroly ani testy nic nevypíšou. Při chybě ukážou nejvýš 60 řádků a celý výpis uloží do `var/check/{kontrola}.log`.
- Kód do zásoby nepiš. Ten, který nemá volajícího, najde `task check:deadcode` a patří smazat.
- Jak napsat commit, popisuje stránka [Commit guidelines](shared/commit-guidelines.md). Tvar zprávy hlídá hook.

| Příkaz | Co udělá |
| --- | --- |
| `task check` | Všechny kontroly, s `PACKAGES=clock,agent` jen pro ty balíčky |
| `task test` | Testy |
| `task fix` | Opraví, co jde opravit samo, a zformátuje |
| `task doctest` | Zformátuje a spustí ukázky v docblocích |
| `task protocol` | Vygeneruje typy API ze specifikace |
| `task migrations NAME=…` | Vygeneruje migraci SQLite z tabulek v kódu |
| `task docs` | Vygeneruje `docs/**/*.md` ze zdroje `assets/docs`, viz [Dokumentace](documentation.md) |
| `task docs:watch` | Totéž průběžně, přepíše jen stránky změněné úpravou zdroje nebo kódu |
| `task drizzle:studio` | Otevře Drizzle Studio nad `builders.db`, s `DATA=var/data` nad zkušebními daty |
| `task mutate` | Najde změny kódu, kterých si testy nevšimnou, třeba s `PACKAGES=timesheet` |
| `task check:deadcode` | Najde exporty a metody bez volajícího, je i v `task check` |
| `task check:reuse-principle` | Zkontroluje, že soubory a balíčky odpovídají tomu, kdo kód čte. Je součástí `task check` |
| `task imports` | Vypíše, kdo soubor importuje a které exporty bere, s `MODULE=./packages/workflows/src/review.ts` |
| `task start` | Pustí server a web na popředí, trvale je drží agent, viz [Provoz](server.md) |
| `task build` | Postaví web do `dist/mintlify` a rozšíření Raycastu do `dist/raycast` |
