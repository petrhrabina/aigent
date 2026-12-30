---
title: Raycast
description: 'Menu, seznamy a widgety nad API serveru. Volby najdeš v nastavení Raycastu u daného commandu.'
icon: command
---

# Raycast

| Command nebo widget | Co ukazuje | Co jde nastavit |
| --- | --- | --- |
| Top Menu | Menu v liště: dnešní čas, stav služeb, úlohy z Taskfile, nepřečtené zprávy z Chatu, komentáře z Asany a podezřelé procesy | Jak často se synchronizují úlohy a upozornění, sekce menu, zdroje, skupiny chatu, text v liště, oznámení |
| Processes | Procesy na pozadí | Řazení, skupiny, detail, obnovování |
| Watched Spaces | Prostory Chatu, které Top Menu hlídá | Výběr prostorů přímo v seznamu |
| Cron | Joby serveru s rozvrhem, dalším během a výstupem posledního běhu, posledních 50 běhů jobu | Nic |
| Sync | Stav syncu úkolů a měsíce, akce Sync Tasks spustí sync úkolů | Nic |
| Buckets | Buckety ActivityWatch a strom kategorií proti kategoriím v ActivityWatch | Filtr kategorií podle stavu přímo v seznamu |
| KPI | Výdělek měsíce proti cíli a ukazatele | Nic |
| Workflow | Úkoly boardu s běhy workflow: stav přípravy, příprava, start Context, Statics a Review po potvrzení, kroky běhu, odeslání schválených konceptů a archivace | Pohled boardu přímo v seznamu |
| Timesheet | Dny měsíce tak, jak půjdou do timesheetu: změřeno, ostatní, ručně, schůzky, co už v timesheetu je a co se odešle | Měsíc přímo v seznamu |
| Invoices | Vystavené faktury s PDF na Drive a nová faktura měsíce z hodin v timesheetu | Měsíc nové faktury přímo v seznamu |
| Services, Latency, Machine | Widgety služeb, odezvy a počítače | Rozložení, období, měřidla a obnovování |

## Workflow

- Seznam úkolů je `GET /api/board` pro zvolený pohled a u úkolu ukazuje jeho otevřené běhy z `GET /api/workflow/runs`.
- Úkol má řádek Preparation se stavem z `GET /api/workflow/prepare/{key}` a akcí Prepare Task (`POST` na stejnou cestu).
- Každé workflow má řádek se stavem otevřeného běhu a v detailu kroky, pokusy, dobu a cenu z `GET /api/workflow/runs/{workflow}/{key}`.
- Start běhu (`POST /api/workflow/runs`) se nejdřív zeptá, protože běh volá placené modely. Proč běh spustit nejde, řekne server a rozšíření jeho důvod ukáže.
- Archive Run (`POST /api/workflow/runs/{workflow}/{key}/archive`) je jen u doběhlého běhu. Po archivaci jde spustit nový.
- Send Approved Drafts to GitLab je u doběhlého Review. Načte koncepty (`GET /api/workflow/runs/{workflow}/{key}/{run}/drafts`), zeptá se s názvem úkolu a počtem schválených a neodeslaných a potvrzený počet pošle (`POST` na stejnou cestu s `/send`). Když se počet mezitím změnil, server nic nepošle a vrátí `409`.
- Koncepty se schvalují a upravují v Drizzle Studiu, postup je na stránce [Code review](workflow/review.md#komentáře-do-gitlabu).
- Seznam úkolu se obnovuje po 5 sekundách.

## Timesheet

- Dny měsíce jsou z `GET /api/timesheet/month`. Den má rozpad položek v sekundách, hodiny k odeslání a stav: `pending` se teprve odešle, `sent` už v timesheetu je, `changed` se od timesheetu liší.
- Recompute Month volá `POST /api/timesheet/recompute`. Server přepočítá zastaralé dny trackeru v měsíci a potom uložený stav timesheetu. Počet zastaralých dnů v názvu akce je z `GET /api/tracker/aggregation/status`.
- Send to Timesheet nejdřív zjistí počet změn (`GET /api/timesheet/submission`) a zeptá se. Po potvrzení pošle potvrzený počet (`POST /api/timesheet/submission`). Když se plán mezitím změnil, server nic nezapíše a vrátí `409`.
- Odeslat nejde, když timesheet není dostupný (`GET /api/timesheet/connection`) nebo měsíc nemá uložený stav. Důvod je v souhrnu měsíce.
- Ruční čas, schůzky, ukazatele KPI a profil faktury se upravují v Drizzle Studiu (`task drizzle:studio`), rozšíření pro ně formuláře nemá. Tabulky popisuje stránka [Data](server/storage.md).

## Invoices

- Seznam faktur je `GET /api/invoice`. Řádek otevře PDF na Drive, složku faktur otevře Open Drive Folder podle profilu z `GET /api/invoice/profile`.
- Create Invoice načte koncept měsíce (`GET /api/invoice/draft`) a jeho náhled se součty a problémy (`POST /api/invoice/preview`). Náhled nic neukládá.
- Issue Invoice je jen u konceptu bez problémů v měsíci, který fakturu ještě nemá. Po potvrzení volá `POST /api/invoice`: server vyrobí PDF, nahraje ho na Drive a uloží záznam.
- Koncept se v rozšíření neupravuje. Údaje bere z profilu faktury a z hodin v timesheetu.

## Synchronizace

- Raycast spouští menu každou minutu. Dokud jsou uložená data mladší než zvolený interval, menu je jen vykreslí a server nevolá.
- Otevření menu a akce Refresh načtou data hned.
- Ikona menu má jednu barvu podle nejvážnějšího stavu: průběh startu, selhání, služba mimo provoz, upozornění, běžící úloha. Text vedle ní skládá služby mimo provoz (`⚠`), běžící úlohu (`▶`) a upozornění (`✉`).
- Vypnutý zdroj server vůbec nenačítá, takže kvůli němu nejde ven žádný požadavek.

## Úpravy

- Rozšíření nemá vlastní data ani logiku domén, všechno bere z [API](server/api.md).
- Zdroje commandů i widgetů leží ploše v `packages/raycast/src/*.tsx`, ikony v `assets/raycast/`.
- Nová volba patří do `preferences` daného commandu nebo widgetu v `packages/raycast/package.json`.
- Command, widget ani rozšíření nepřejmenovávej. Uživatel by přišel o svoje zkratky a widgety.
- `task build:raycast` sestaví rozšíření do `dist/raycast`, `task raycast:install` ho odtud zkopíruje do Raycastu a řekne mu, ať znovu načte manifest. `task build` udělá obojí i s webem. Vývojový režim s živým načítáním není. Po změně API se rozšíření instaluje až po restartu serveru.
- Seznam commandů a widgetů drží Raycast ve své databázi a ze složky rozšíření si ho sám nenačte, ani po restartu. Obnoví ho až odkaz `raycast://cli/builders/build-refresh`, který posílá `task raycast:install`. Bez něj by dál spouštěl odebrané commandy a hlásil `Missing executable`, nové by neukázal.
- Po změně předvoleb v manifestu Raycast restartuj, jinak menu na pozadí dostává staré předvolby a neobnovuje se.
