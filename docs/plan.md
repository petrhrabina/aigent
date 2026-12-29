# Plán přepisu Aigentu z Floemu na gpui-kit

Zadání pro orchestrátora, který přepis řídí od prvního kroku do cílového stavu (kapitola 9).
Stav k 29. 12. 2026.

**Cíl:** Aigent (`~/code/ade/aigent`, dnes fork Lapce na Floemu) běží na `gpui-kit`, má okno
podle PoC a nad zachovaným backendem IDE novou vrstvu: workspaces, projekty, thready s Claudem,
znalosti a workflows. Hotovo je, když platí celý seznam v kapitole 7.

**Reference**

| Projekt | K čemu slouží | Jak ho použít |
|---|---|---|
| `~/code/ade/gpui` | **vzhled a chování okna**. PoC nad mock daty, jeho crates se stanou základem UI (R15) | `CLAUDE.md` popisuje okno a model, `task app:preview` vyrobí obrázky stránek do `var/preview`, `task run` okno spustí. Testy v `crates/workbench/tests` a `crates/app_state/tests` jsou popis chování |
| `~/code/ade/claude-agent` | **náhrada bridge pro thready i workflows**. Crate nad Claude Agent SDK, v Aigentu bude ve složce `sidecar/` | `README.md` (API a protokol), `crate/src`, `crate/examples/chat.rs` a `workflow.rs`, vzorky zpráv v `crate/tests/samples` |
| `~/code/ade/zed-fork` | **vzor technických rozhodnutí**, hlavně pro model dokumentu a LSP. Kód se nekopíruje (GPL) | místa uvedená u fází 2 a 9 a v příloze A.2 |
| Aigent, tag `floem-final` | **popis chování, které se zachovává**, a zdroj čisté logiky | `git show floem-final:crates/…`, `docs/` na tom tagu |

## 1. Jak s dokumentem pracovat

| Kapitola | Co v ní je | Kdy ji číst |
|---|---|---|
| 2. Vize a zadání | co uživatel chce, jeho slovy | jednou na začátku, a kdykoli si nejsi jistý záměrem |
| 3. Rozhodnutí | všechno, co je rozhodnuté, a kdo to rozhodl | před každou fází |
| 4. Cílová podoba | architektura, domovská složka, data, okno | před každou fází |
| 5. Zásady implementace | pravidla práce | jednou, pak je dodržovat |
| 6. Fáze 0 až 11 | práce v pořadí, v jakém se má plnit | vždy jen fázi, na které pracuješ |
| 7. Cílový stav | kontrolní seznam hotového přepisu | na konci |
| 8. Mimo rozsah | co se teď nedělá | když tě láká něco přidat |
| 9. Orchestrace | kdo přepis řídí, první krok, proces balíčku práce, kontrola a sloučení | **nejdřív**, a pak před každým balíčkem |
| Přílohy A až F | rozbor Aigentu a kitu, na kterém plán stojí | části, na které fáze odkazuje |

Značky jistoty v přílohách: bez značky je ověřeno čtením kódu, **(odhad)** je úsudek,
**(ověřit)** je tvrzení, které má potvrdit pokus v příslušné fázi.

## 2. Vize a zadání

Řekl uživatel 29. 12. 2026. Tato kapitola je daná a nepřepisuje se.

### 2.1 Vize

- Aigent, jak je (malé, ale funkční IDE), a nad ním vrstva navržená v PoC.
- Vrstva: správa workspaces a jejich projektů, s **prioritou agent panelu s chatem**, řízení
  a správa znalostí workspace a projektu, spouštění workflows a jejich Observatory.
- K tomu terminál a editor.
- Vše je rozpracované, uživatel denně pracuje v Zedu. **Zpětná kompatibilita se neřeší.**

### 2.2 Přepis na místě

- Starý Aigent se nepoužívá. Přepíše se celý ve stejném repozitáři. **Archivem je historie gitu.**
- Postup: vzít podobu projektu Aigent, **vysekat z něj Floem a nahradit ho gpui-kitem**, který je
  lepší a rozsáhlejší.
- Co jde zachovat, zachová se. Je to fork funkčního IDE a ta funkčnost má cenu.

### 2.3 Zásada: nejlepší výsledek za nejméně snahy

- Uživatel dává vizi a představy. Úkolem agenta je opravit, co je v nich chybně, nabídnout lepší
  možnost s vysvětlením a navrhnout řešení **co nejméně komplikované**.
- Teď je důležité **zprovoznit základ**. Na vylepšování, další funkce a optimalizace bude čas potom.
- Kde je potřeba vlastní řešení nebo větší úprava, inspirovat se v Zedu, aby se předešlo nástrahám.

### 2.4 Zed jako vzor

- Vrstva mezi editorem z kitu a proxy (model dokumentu, synchronizace úprav, adaptéry LSP) je
  místo, kde se má postupovat **velmi opatrně a stavět precizně**.
- Vzorem je Zed v `~/code/ade/zed-fork`. V důležitých věcech je reprezentativní.
- Kód se **nekopíruje** (GPL). Čerpají se technická rozhodnutí: jak to řeší, proč, jakým potížím
  se tím vyhnuli. Před implementací nové věci se podívat, jak ji udělal Zed.

### 2.5 Terminál: potřebný, ale ne hlavní

Terminál je hlavně pro uživatele, když chce příkazy psát sám. Stačí:

- skákat po slovech a řádcích modifikačními klávesami se šipkami, včetně mazání backspacem,
- rozdělit terminál vodorovně i svisle,
- víc záložek a jejich přemisťování tažením.

### 2.6 Claude: bridge mizí, nahradí ho `claude-agent`

- Bridge (proces v Bunu z projektu Builders) a vše kolem něj zmizí.
- `~/code/ade/claude-agent` je vrstva jen pro použití Claude Agent SDK. **Je připravená na
  zařazení do projektu: bude v `aigent/sidecar`** a půjdou přes ni thready i workflows.
- Vrstva v TypeScriptu se drží na **minimu**. Co dává smysl a nesníží možnosti SDK ani
  efektivitu, píše se v Rustu.

### 2.7 Workflows: v Rustu, skládané z „bricks“

- Workflows se píšou v Rustu.
- V Rustu se nadefinuje pár stavebních kamenů (**bricks**). V aplikaci se z nich **dynamicky**
  skládají konkrétní workflows na míru workspace a projektu.
- Brick **agent**: v aplikaci se napíšou instrukce, podle identifikátoru se připojí konkrétní
  části dokumentace z Pages (přidají se do kontextu), nastaví se strukturovaný výstup, model,
  effort a další. Výsledkem je jeden krok.
- Brick **fetch**: nastaví se URL. Při tvorbě se fetch pustí a vrátí obsah. Z něj se přes
  identifikátory nebo regex vybere, které části se vezmou, a napárují se na výstup. Výsledkem je
  další krok.
- Kroky se spojují, když jsou jejich schémata **vstupu a výstupu kompatibilní**. Tak se poskládá
  celé workflow.

### 2.8 Stránky a znalosti

- **MDX je šablona a struktura stránek.** Jedna sada šablon platí pro všechny workspaces, druhá
  pro všechny projekty. Struktura je tak konzistentní napříč projekty.
- Když workspace nebo projekt pro některou sekci nebo stránku nemá obsah, sekce nebo stránka se
  **nenabídne**.
- Vlastní komponenty místo JavaScriptu. Funkce TypeScriptu (`.map` a podobné) povolené nejsou.
- Data jsou v **SQLite**. Komponenta dostane data dotazem.
- Dokumenty a data v nich **nikdy nepíše agent ručně**. Vznikají automaticky: programem nebo ze
  strukturovaného výstupu agentů k tomu určených.
- Soubory Markdownu se **negenerují**. Agenti dostanou přes SDK nástroje aplikace na hledání
  a čtení dokumentace. Data jsou tak vždy aktuální a odpadá starost o generování i ochrana
  složky s dokumentací před zápisem agentů.

Původní představa zápisu (pro záznam, nahrazená rozhodnutím R19):

```mdx
<List
  items={price_list.filter(active.eq(true)).order(name.asc()).select((name, price)).load(ctx.db)?}
  footer={format!("Celkem: {} Kč", price_list.filter(active.eq(true)).select(sum(price)).first::<Option<i64>>(ctx.db)?.unwrap_or(0))}
/>
```

Tenhle zápis je DSL Dieselu, které překládá kompilátor Rustu. Stránka se vyhodnocuje za běhu,
takže ho nejde pustit. Uživatel zvolil SQL v atributu komponenty.

### 2.9 Domovská složka a data

- `~/.aigent` je domovská složka aplikace. Jsou v ní konfigurace, šablony stránek, databáze, logy.
- V TOML je **jen** `settings.toml` a `keymap.toml`.
- Všechno ostatní je v SQLite, **včetně seznamu workspaces**. Workspaces se nastavují
  v aplikaci, žádné procházení složky s kódem a hledání repozitářů.
- Soubory CSV a JSON jen v nezbytném minimu, hlavně jako konfigurace. Výjimka: logy, přepisy
  a ladicí záznamy v `jsonl`.
- Schémata dat jsou běžné JSON Schema v `~/.aigent/schema/*.json`. Aplikace je předává sidecaru
  jako požadovaný strukturovaný výstup.

### 2.10 Okno a pojmy

- **Thread** je rozhovor s Claudem, se kterým jde komunikovat. **Agent** je agent ve workflow,
  řízený programem. Slovo „session“ se nepoužívá.
- Podoba Zed forku (projekty v horní liště a pod nimi lišta se záložkami agentů) se nepřebírá.
- Přepínač levého sidebaru patří do title baru vedle šipek zpět a vpřed.
- Ve status baru zůstane jen přepínač spodní části s terminálem, zarovnaný ke kraji jako ve VS Code.
- Do status baru přijdou **záložky threadů**: všechny thready workspace s indikátory stavu jako
  v Zed forku (pracuje, čeká, klid, hotovo, chyba). Klik na záložku otevře pravý panel
  s daným threadem. Vpravo u záložek je `+` na nový thread.
- Seznam Sessions se ze sidebaru odebere, u workspace i u projektů. Informace o threadu (projekt,
  `cwd`) jsou u něj v panelu: `<projekt> › <název threadu>`, bez projektu jen název. Workspace
  se neuvádí, je vidět z okna. Tamtéž se thread přesouvá k projektu a archivuje.
- Archivované thready se hledají přes paletu.
- Paleta podle předpony: žádná = soubory, `>` příkazy, `@` thready (aktivní a archivované, podle
  času poslední komunikace), `:` workspaces a projekty, `/` úlohy z Taskfile, `#` hledání
  v souborech workspace.
- Střed okna má jeden pruh záložek (stránka a soubory), thread je v pravém panelu (zvoleno
  z možností).

## 3. Rozhodnutí

**Kdo rozhodl:** U = uživatel (zadání nebo výběr z možností), A = agent podle zásady 2.3.
Rozhodnutí A může uživatel kdykoli změnit, ostatní bez něj neměň.

| # | Rozhodnutí | Kdo | Proč |
|---|---|---|---|
| R1 | Přepis na místě ve stejném repozitáři. Starý stav dostane tag `floem-final`, práce jde na nové větvi. Bez zpětné kompatibility | U | projekt se nepoužívá, historie gitu je archiv |
| R2 | GPUI jen přes `gpui_kit::*`, žádný cizí crate nad GPUI | A | jiná verze GPUI = jiné typy a druhé GPUI v grafu |
| R3 | Editor z kitu, bez forku kitu | A | 53 tisíc řádků editoru hotových. Fork = vendorovat oba crates kitu |
| R4 | `proxy`, `rpc`, `plugin_host` beze změny architektury. `floem_rope` v nich zůstane jako datový typ | A | 20 tisíc řádků se 161 testy bez Floemu |
| R5 | Zvýraznění syntaxe dělá kit. Z `language` zůstane tabulka jazyků a stahování gramatik | A | kit parsuje na pozadí a jen viditelnou část |
| R6 | Diff je komponenta kitu. Nedá se do něj psát | A | hotová, umí víc než dnešní diff (příloha A.6) |
| R7 | Markdown kreslí `TextView` kitu. Mermaid a matematika jako pluginy | A | streamování přepočítá jen poslední blok |
| R8 | Střed okna má jeden pruh záložek: první je stránka, další soubory a diffy. Thread je v pravém panelu. Žádný strom rozdělení editorů | U | stejné rozdělení jako Zed a VS Code, chat je vidět vedle čehokoli |
| R9 | Příkazy jsou akce GPUI, focus řídí GPUI | A | dva systémy focusu se spojí do jednoho |
| R10 | Bridge, ACP a panel úloh Builders zmizí. Thready i workflows jdou přes crate `claude-agent`, který se přesune do `aigent/sidecar` | U | TypeScript na minimum |
| R11 | Jeden proxy na kořen (hlavní složka nebo worktree), spuštěný prvním použitím nástroje. Jeden `Claude` (proces se SDK) na účet pro celou aplikaci | A | dnešní „proxy na záložku okna“ v novém okně není |
| R12 | Model dokumentu a LSP se staví podle rozhodnutí Zedu, bez kopírování | U | Zed tyhle potíže už vyřešil |
| R13 | Terminály jsou v `DockArea` kitu | A | záložky, tažení a rozdělení jsou v něm hotové |
| R14 | Workflows běží v Rustu a skládají se z bricks | U | nezávislost na Builders |
| R15 | **UI vznikne z PoC:** crates PoC se přenesou do repozitáře Aigentu, UI crates Aigentu se odstraní. Z nich se bere jen čistá logika a popis chování | U | PoC je otestovaný vzor pro GPUI a má cílové rozvržení |
| R16 | **Pořadí střídavě po řezech** (kapitola 6): editor, chat, diff, stránky, terminál, projekty, hledání, LSP, workflows, nastavení | U | po čtyřech fázích jde s agentem pracovat |
| R17 | Domovská složka `~/.aigent`. V TOML jen `settings.toml` a `keymap.toml` | U | |
| R18 | Jedna databáze SQLite `~/.aigent/aigent.db` pro všechno, co vzniká v aplikaci: workspaces, projekty, worktrees, údaje o threadech, workflows, běhy, data stránek, stav okna | U, tvar A | jedno pravidlo, vazby hlídá databáze, stránky se dotazem dostanou ke všemu |
| R19 | Stránky jsou šablony MDX v `~/.aigent/pages`. Komponenta bere data dotazem SQL v atributu, spojení jen pro čtení. Markdown se negeneruje, agent čte stránky nástroji aplikace | U | žádný vlastní jazyk, data vždy aktuální |
| R20 | Druh dat = JSON Schema v `~/.aigent/schema/<druh>.json`. Záznamy leží v jedné tabulce, nad ní je pro každý druh pohled se sloupci podle schématu | U (schéma v souborech), A (tabulka a pohledy) | žádné migrace, stejné schéma slouží výstupu agenta i spojování bricks |
| R21 | Přístup k SQLite přes `rusqlite`, ne Diesel | A | dotazy ze šablon jsou text SQL za běhu. Diesel by přidal druhý způsob a schéma v kódu |
| R22 | Engine workflows běží v procesu aplikace. Běh, který aplikace nedokončila, je po startu označený jako přerušený | A | nejjednodušší. Vlastní proces až bude potřeba |
| R23 | Jen macOS | A | Aigent je na větvi `macos-only` |
| R24 | Motivy ve formátu kitu, výchozí One Dark. Motivy Lapce se nepřevádějí | A | bez zpětné kompatibility není co převádět |
| R25 | Hostitel pluginů (volty) zůstává, protože jím startují jazykové servery. Panel pluginů se nedělá | A | zachovat, co funguje. Nainstalované volty se zkopírují ručně |
| R26 | Staré UI testy se hromadně nepřenášejí. Každá fáze píše vlastní testy chování, které zavádí, a staré testy jí slouží jako seznam scénářů | A | 847 testů je svázaných s Floemem a s rozvržením, které mizí |
| R27 | Thready jsou záložky ve status baru, v sidebaru jejich seznam není. Paleta má režimy podle předpony (4.7) | U | |
| R28 | Pojmy: thread = rozhovor s Claudem, agent = agent ve workflow | U | |
| R30 | **Vše probíhá lokálně:** agent pouští `task checks`, orchestrátor dělá code review, sloučení do `main` hlídá hook, který pustí celou pipeline. Nic se nepushuje. Po sloučení zaniká worktree i větev | U | čekání na vzdálené kontroly každou opravu násobí |
| R31 | Přepis řídí orchestrátor, session spuštěná v repozitáři Aigentu, bez zastávek (kapitola 9) | U | |
| R29 | Stavové proužky na záložkách nepulzují | A | v klidu se okno nemá překreslovat (příloha B) |

## 4. Cílová podoba

### 4.1 Architektura

```mermaid
flowchart TB
    subgraph UI[UI nad gpui-kit, z PoC]
        W[workbench: okno, akce, klávesy, paleta]
        V[views: sidebar, thread, pages, workflow, file, diff, terminal, problems]
        A[app_state: stav, akce, sloty]
    end
    subgraph Nove[Nová vrstva v Rustu]
        B[backend: trait Backend nad vším níže]
        D[document: model dokumentu, adaptéry LSP]
        ST[store: SQLite]
        PG[pages: šablony MDX, komponenty, dotazy]
        WF[workflow: engine a bricks]
        AC[sidecar: crate claude-agent]
    end
    subgraph Zustava[Převzaté z Aigentu]
        P[proxy: soubory, git, hledání, PTY]
        L[plugin_host: LSP, DAP, volty]
        S[settings, paths, language, buffer, terminal]
    end
    W --> V --> A --> B
    V --> D --> B
    B --> P --> L
    B --> ST
    B --> PG --> ST
    B --> WF --> AC
    WF --> PG
    WF --> ST
    B --> AC --> X[Claude Agent SDK a Claude Code]
```

- Views stav jen čtou a volají akce `AppState`. `AppState` volá `Backend`. To je vzor z PoC a zůstává.
- `Backend` má dotazy a **proud událostí** (stav gitu, diagnostika, výstup terminálu, zprávy
  agenta, změna záznamů). PoC má jen dotazy, proud přibude ve fázi 1.
- `mock_backend` z PoC zůstává pro testy okna.

### 4.2 Crates

| Crate | Původ | Co dělá |
|---|---|---|
| `proxy`, `rpc`, `plugin_host`, `buffer`, `encoding`, `pty`, `terminal`, `language`, `text_util`, `settings`, `paths`, `http_client`, `meta`, `release_channel`, `mermaid`, `math`, `app_types` | Aigent | backend, příloha A |
| `domain`, `app_state`, `diagnostics`, `ui`, `sidebar`, `overview`, `project_view`, `thread_view`, `workflow_view`, `file_view`, `diff_view`, `terminal_view`, `problems_view`, `workbench`, `app`, `mock_backend` | PoC | okno a jeho části |
| `store` | nový | SQLite: tabulky aplikace, záznamy, pohledy, stav okna |
| `backend` | nový | `domain::Backend` nad proxy, `store`, `pages`, `workflow`, `claude-agent` |
| `document` | nový | model dokumentu, synchronizace s proxy, adaptéry LSP |
| `claude-agent` (složka `sidecar/`) | projekt `~/code/ade/claude-agent` | rozhovor s Claudem (`open`), krok s typovaným výstupem (`run`), uložené rozhovory (`conversations`), nástroje aplikace (`Tool`). Uvnitř má přeložený program v TypeScriptu se SDK |
| `pages` | nový | šablony MDX, komponenty, dotazy, podoba pro agenta |
| `workflow` | nový | engine, bricks, schémata |

Jména `ui` a `terminal_view` nesou v Aigentu i v PoC jiný kód. Platí verze z PoC, verze Aigentu
se odstraní ve fázi 0.

### 4.3 Domovská složka

```text
~/.aigent/
├── settings.toml          nastavení aplikace, účty
├── keymap.toml            klávesy
├── pages/*.mdx            šablony stránek workspace
├── pages/projects/*.mdx   šablony stránek projektu
├── schema/*.json          JSON Schema: druhy dat a výstupy agentů
├── aigent.db              SQLite
├── logs/                  log běhu a problems.jsonl
├── runs/<běh>/<krok>.jsonl   zprávy SDK jednotlivých kroků workflow
└── plugins/ grammars/ queries/ themes/
```

- Proměnná `AIGENT_HOME` složku přesune. Testy vždy používají dočasnou složku.
- Přepisy rozhovorů si drží Claude Code sám (`~/.claude/projects`). Aplikace je čte přes
  `claude-agent`. Jeho program se SDK se rozbaluje do `~/Library/Caches/claude-agent`.

### 4.4 Databáze

Návrh tabulek. Přesné sloupce určí fáze, která tabulku zavádí.

| Tabulka | Co drží | Fáze |
|---|---|---|
| `workspace` | id, jméno, `cwd`, ikona, pořadí, nastavení | 1 |
| `ui_state` | klíč → JSON: rozměry okna, otevřené záložky, rozvržení terminálů | 1 |
| `thread_meta` | id rozhovoru, workspace, projekt, nepřečteno, koncept zprávy. Název a archivaci drží Claude Code (`conversations`) | 3 |
| `record` | druh, workspace, projekt, klíč, data JSON, čas, běh, který záznam zapsal | 5 |
| `project` | id, workspace, jméno, popis, archiv | 7 |
| `worktree` | projekt, `cwd`, větev | 7 |
| `workflow` | id, workspace nebo projekt, jméno, definice JSON | 10 |
| `run`, `run_step` | běh a jeho kroky: stav, časy, cena, výstup JSON, chyba | 10 |

- Pro každé schéma v `~/.aigent/schema/<druh>.json` vytvoří aplikace pohled `<druh>` se sloupci
  `workspace`, `project`, `key` a jedním sloupcem na každou vlastnost schématu.
- Šablony vidí i pohledy nad tabulkami aplikace (`workspaces`, `projects`, `threads`, `runs`),
  takže přehledy jsou také šablony.
- Migrace přes `user_version`, bez knihovny.

### 4.5 Stránka

```mdx
---
title: Ceník
icon: receipt
order: 30
---

<Section title="Aktivní položky">
  <Table query="select name, price from price_list
                where workspace = :workspace and active order by name" />
  Celkem: <Value query="select sum(price) from price_list
                        where workspace = :workspace and active" /> Kč
</Section>
```

- Parametry `:workspace` a `:project` dosadí aplikace podle toho, pro co se stránka kreslí.
- Dotaz je jeden `SELECT`. Spojení je otevřené jen pro čtení a dotaz má časový limit.
- `Section` se skryje, když všechny dotazy uvnitř vrátí nula řádků. `null` ve `Value` je totéž, jinak
  by se kvůli `sum` neskryl ani příklad výše. Stránka, která má skryté
  všechny sekce a žádný jiný obsah, se v seznamu nenabídne.
- Každá komponenta má dvě podoby: view pro okno a Markdown pro agenta.
- Nástroje pro čtení stránek (dostane je každý thread i každý agent workflow): seznam stránek,
  přečtení stránky nebo sekce, hledání ve stránkách.
  Vyhodnocují se v okamžiku volání pro workspace a projekt daného threadu nebo běhu.

### 4.6 Workflow

```mermaid
flowchart LR
    K1[krok fetch: zadání] -->|schéma ticket| K2[krok agent: rozbor]
    K2 -->|schéma findings| K3[krok agent: kontrola]
    K3 -->|uložit jako záznamy findings| DB[(record)]
    DB --> PG[stránka Nálezy]
```

| Pojem | Co to je |
|---|---|
| Brick | druh kroku v Rustu: schéma nastavení, provedení. Na začátku `agent` a `fetch` |
| Krok | brick s nastavením, jménem schématu vstupu a výstupu a seznamem kroků, ze kterých bere vstup |
| Workflow | kroky a spojení, uložené jako JSON v tabulce `workflow` |
| Spojení | smí vzniknout, když každé povinné pole vstupu je ve výstupu předchozího kroku se stejným typem |
| Běh | provedení: kroky bez nevyřízeného vstupu běží souběžně, stav se po každém kroku ukládá |
| Uložení výstupu | krok může výstup zapsat jako záznamy druhu daného schématem výstupu. Tak vznikají data stránek |

### 4.7 Okno

Podobu určuje PoC (`~/code/ade/gpui`, jeho `CLAUDE.md` a obrázky z `task app:preview`).

```text
┌ Aigent  [sidebar] [←] [→]        pole palety                     ▷ úlohy   nabídka ┐
│ sidebar          │ střed: [Stránka] [main.rs] [diff …]            │ panel threadu   │
│  workspace       │                                                │  projekt › název│
│  projekty        │                                                │  přepis         │
│  worktrees       ├────────────────────────────────────────────────┤  zpráva         │
│  nástroje        │ spodní panel: terminály                        │                 │
├──────────────────┴────────────────────────────────────────────────┴─────────────────┤
│ [terminál] větev, problémy │ thready: ◌ Oprava testů │ Rozbor ▁ │ [+] │ Ln, Col · jazyk │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

| Část | Co ukazuje |
|---|---|
| Title bar | přepínač sidebaru, zpět a vpřed, pole palety, spuštění úlohy, nabídka aplikace |
| Sidebar | workspace, projekty, worktrees, nástroje (Explorer, Search, Changes, Pages, Workflows). **Seznam threadů v něm není** |
| Střed | jeden pruh záložek. První je stránka (přehled, projekt, znalosti, workflow, problémy; zpět a vpřed listují v ní), další jsou soubory a diffy |
| Panel threadu | vpravo, jeden thread: hlavička `projekt › název` (bez projektu jen název), přesun k projektu, archivace, přepis, zpráva |
| Spodní panel | terminály, jen pod středem |
| Status bar | vlevo přepínač spodního panelu, kořen s větví a problémy. Uprostřed záložky threadů a `+`. Vpravo řádek, sloupec, jazyk |

**Thready ve status baru**

- Záložku má každý nearchivovaný thread workspace, i ty z projektů a worktrees. Nejnovější je
  vpravo, záložka se při aktivitě nepřesouvá. Když se nevejdou, pruh se posouvá k aktivní.
- Klik otevře panel s threadem. Klik na záložku zobrazeného threadu panel zavře.
- Tlačítko na záložce thread archivuje. Thread, který pracuje nebo čeká, ho nemá.
- `+` za záložkami založí nový thread v aktuálním kořenu.
- Archivované thready se hledají paletou (`@`).

| Stav threadu | Záložka |
|---|---|
| pracuje | spinner před názvem |
| čeká na uživatele (povolení, otázka) | žlutý proužek dole |
| selhal | červený proužek dole |
| dokončil, když se uživatel nedíval | slabý zelený proužek, dokud thread neotevře |
| klid | nic |

Proužky nepulzují. Jediná animace je spinner, a jen dokud je vidět.

**Paleta**

| Předpona | Co hledá | Enter |
|---|---|---|
| žádná | soubory kořene | otevře soubor |
| `>` | příkazy, s klávesami | spustí příkaz |
| `@` | thready workspace: aktivní, pak archivované, podle poslední komunikace | otevře thread v panelu |
| `:` | workspaces a projekty | přepne |
| `/` | úlohy z Taskfile kořene | pustí v terminálu |
| `#` | text v souborech kořene | otevře soubor na řádku |
| `?` | seznam předpon | vloží předponu |

Pole palety a `cmd-p` otevírají soubory, `cmd-shift-p` příkazy. Skok na řádek se píše
v režimu souborů jako `soubor:řádek`. Symboly z LSP dostanou předponu, až přijdou na řadu (fáze 9).

Nástroje pracují nad kořenem (worktree nebo hlavní složka), který následuje otevřený thread.

## 5. Zásady implementace

**Postup**

1. Fáze se plní v pořadí. Fáze je hotová podle svého „Hotovo, když“.
2. Na začátku fáze přečti části příloh, na které odkazuje, a kód Aigentu, který nahrazuje.
   Odstraněný kód je v gitu: `git show floem-final:crates/…`.
3. Kde fáze říká „podle Zedu“, nejdřív přečti uvedená místa v `~/code/ade/zed-fork/crates`
   a zapiš rozhodnutí do `docs/decisions.md`: co Zed dělá, proč, co z toho bereme. Teprve pak piš kód.
4. Pokus (P1 až P9) je první krok fáze. Když nevyjde, zvol záložní cestu z přílohy D, zapiš
   rozhodnutí do `docs/decisions.md` a pokračuj.

**Rozsah**

5. Dělej jen to, co fáze jmenuje. Seznam „Nedělá se“ je závazný stejně jako seznam kroků.
6. Když se nabízí jednodušší cesta ke stejnému výsledku, použij ji a zapiš proč.
7. Rozhodnutí U z kapitoly 3 neměň. Když je nejde dodržet, zvol cestu nejblíž vizi z kapitoly 2,
   zapiš ji do `docs/decisions.md` a uveď ji v závěrečné zprávě.

**Kód**

8. GPUI jen přes `gpui_kit::*`. O chování kitu rozhodují jeho zdrojáky
   (`~/.cargo/registry/src/*/gpui-component-1.2.0`, `gpui-base-1.2.0`), ne dokumentace.
9. Z kódu Zedu se nekopíruje nic: ani funkce, ani komentáře, ani stavba souboru.
   Z `boltz-terminal` a `gpui-keybinding` také nic (příloha C).
10. Chyby se nezamlčují. Žádné `.ok()`, `let _ =` ani `unwrap_or_default()` nad `Result` bez
    záznamu. Deník problémů z PoC (`diagnostics`) platí pro celou aplikaci.
11. Views stav jen čtou a volají akce `AppState`. Nová data = metoda nebo událost v `Backend`.
12. Logika, která nepotřebuje okno, patří do crate bez GPUI.
13. Jazyk komentářů, názvů a textů v UI a pravidla commitů určuje `CLAUDE.md` repozitáře Aigentu.

**Ověření**

14. Každá fáze přidá testy stavu (vzor `app_state/tests`) a testy celého okna nad `mock_backend`
    (vzor `workbench/tests/ui.rs`). Testy backendových crates musí procházet po celou dobu.
15. Agent před commitem nic nepouští, commit ověří hook testy všeho, co mohla změna rozbít. Všechny kontroly (`task checks:full`) běží v polovině zbývající práce a na konci.
    Hotovo je, co je v `main`.
16. Skutečný Claude stojí peníze. Testy používají náhradu Clauda, kterou má `claude-agent` ve svých testech (`sidecar/crate/tests`).
    Placené běhy jen na pokyn uživatele.
17. Na konci fáze napiš, co je ověřené testem, co jen ručně a co vůbec.

## 6. Fáze

```mermaid
flowchart LR
    F0[0 backend bez Floemu] --> F1[1 okno]
    F1 --> F2[2 editor] --> F3[3 chat] --> F4[4 změny a diff]
    F4 --> F5[5 stránky] --> F6[6 terminál] --> F7[7 projekty]
    F7 --> F8[8 hledání] --> F9[9 LSP] --> F10[10 workflows] --> F11[11 nastavení]
```

Po fázi 4 jde v aplikaci pracovat s agentem a projít jeho změny.

Pokusy, které odstraňují největší nejistoty, a fáze, do které patří:

| # | Pokus | Otázka | Fáze |
|---|---|---|---|
| P1 | editor kitu + proxy + `rust-analyzer` | drží se kopie textu v proxy s editorem a dojde diagnostika? | 2 |
| P2 | `claude-agent` v okně GPUI | funguje crate s úlohami GPUI a stačí typy zpráv na přepis chatu? | 3 |
| P3 | tři stažené gramatiky v kitu | načte je tree-sitter 0.27 a sednou barvy? | 2 |
| P4 | šablona MDX s komponentou a dotazem | dá parser kitu použitelný strom? | 5 |
| P5 | workflow fetch → agent se schématy jako daty | jde ověřit spojení a pustit krok se schématem za běhu? | 10 |
| P6 | `TerminalElement` v `DockArea` | vyjde kreslení po bězích stylu? | 6 |
| P7 | chat nad `TextView`: stream, 500 zpráv | stačí syntaxe a výkon? | 3 |
| P8 | soubor s 200 tisíci řádky a soubor 20 MB | kde je mez editoru kitu? | 2 |
| P9 | test okna nad skutečným backendem | jak test počká na vlákna proxy? | 1 |

### Fáze 0: backend bez Floemu

**Cíl:** repozitář Aigentu obsahuje jen crates, které zůstávají, a přeloží se bez Floemu.
Ověří to tvrzení, na kterém stojí celý plán.

**Čti:** příloha A.1, A.11, A.18, příloha E.

**Kroky**

1. Splň podmínky startu z 9.2 a jako první balíček změň pracovní postup repozitáře podle 9.3.
   Tentýž balíček uloží tento dokument jako `docs/plan.md`.
2. Odstraň crates: `acp`, `agent`, `bridge`, `jsonrpc`, `workflow_ui`, `markdown`,
   `markdown_view`, `agent_ui`, `editor`, `find`, `completion`, `terminal_view`, `debugger`,
   `command`, `keypress`, `common`, `ui`, `tip`, `db`, `workbench`, `lapce`.
3. Z `proxy` odstraň `bridge.rs` a `agent.rs`, z `rpc` zprávy agenta a bridge, ze `settings`
   sekce `[agent]` a `[bridge]` a závislosti na odstraněných crates.
4. Ze `settings` a `app_types` odstraň typy Floemu (`peniko::Color`, `FamilyOwned`, `EditorId`,
   `Point`, `Size`, `Vec2`, `WindowId`). Co sloužilo jen starému UI (panely, rozdělení, uložené
   rozvržení), odstraň celé.
5. `floem-editor-core` nech jen tam, kde ho používá backend, a bez feature `style`.
6. `paths`: všechny složky pod `~/.aigent`, přesun proměnnou `AIGENT_HOME`. Kopii nastavení
   z Lapce odstraň.
7. Zkopíruj projekt `~/code/ade/claude-agent` do složky `sidecar/` (prostá kopie bez `.git`,
   `node_modules`, `dist`, `var` a `target`; jeho historie zůstává v původním repozitáři). `sidecar/crate` přidej mezi crates workspace a do
   tabulky vrstev jako vrstvu 0.
8. Crate se nepřeloží bez `sidecar/dist/sidecar.zst`, který vyrábí jeho `task build` (potřebuje
   Bun). Zapoj tento krok před `cargo build` v taskfilech Aigentu a jeho kontroly (`task checks`
   v `sidecar/`) do `task checks`.
9. Test vrstev (`lapce/src/app/layering.rs`) přesuň do `xtask` a uprav tabulku vrstev. Pravidlo
   `button-tooltip` vypni, dokud ho fáze 11 nepřepíše. Vyčisti `xtask/baseline.txt`.
10. Uprav taskfily, aby `task checks` i `task checks:build` běžely nad tím, co zůstalo.

**Nedělá se:** žádné nové funkce, žádné GPUI, žádné úpravy logiky proxy.

**Hotovo, když**

- `cargo build --workspace` a `cargo test --workspace` projdou,
- `cargo tree -i floem` a `cargo tree -i floem_style` nenajdou nic,
- testy `proxy` (116), `plugin_host` (31), `rpc`, `paths` procházejí bez těch, které patřily
  odstraněnému kódu,
- neplacené testy `claude-agent` procházejí z kořene repozitáře,
- `task checks` i `task checks:build` projdou (bez složky Builders).

**Stav: hotovo 29. 12. 2026.** Větve `rewrite/workflow`, `rewrite/remove-floem`, `rewrite/home-dir`
a `rewrite/sidecar`. Rozhodnutí jsou v [decisions.md](decisions.md), část „Přepis na gpui-kit“.

- **Ověřeno testem:** 382 testů workspace (z toho 111 v `claude-agent`), testy TypeScriptu
  v `sidecar/`, testy proti sestavenému sidecaru, licence a známé díry závislostí, `test:miri`.
  Floem není v grafu závislostí. Testy nezakládají skutečné `~/.aigent`.
- **Jen ručně:** pravidlo `layers` na skutečném porušení, hláška `build.rs` bez sidecaru.
- **Neověřeno:** `task checks:build` jako celek (pouští ho uživatel) a placené testy sidecaru.
- **Jinak, než plán čekal:** stahování gramatik, start aplikace, logování a deník chyb byly
  v odstraněných crates, vrátí je fáze 1 a 2 z tagu. Ikony podle typu souboru v repozitáři nikdy
  nebyly, fáze 11 potřebuje jiný zdroj. Kontroly sidecaru se dělí mezi commit a sloučení
  a `phcs` se pouští ručně (rozhodl uživatel). `mock_backend` v PoC závisí na crate `workflows`.

### Fáze 1: okno nad skutečnými workspaces

**Cíl:** aplikace se spustí, ukáže workspaces z databáze, jejich soubory ve stromu a soubor
jen ke čtení.

**Čti:** příloha A.11, A.12, A.13, A.14, A.23, A.24. PoC: `CLAUDE.md`, `domain/src/backend.rs`,
`app_state/src/loading.rs`, `workbench/tests/ui.rs`.

**Kroky**

1. Přenes crates PoC podle 4.2. `disk_backend` a `workflows` (simulace) nepřenášej, `mock_backend`
   jen jako závislost testů.
2. `store`: `rusqlite` s přibalenou SQLite, tabulky `workspace` a `ui_state`, migrace přes
   `user_version`. Jedno spojení pro zápis na vlastním vlákně, čtení mimo vlákno UI.
3. Do `Backend` přidej proud událostí. `AppState` ho čte jednou úlohou a podle druhu události
   obnoví příslušný slot.
4. `backend`: obal nad proxy podle přílohy A.11 (`request` vrací `Task`, jedna úloha rozděluje
   oznámení). Proxy vzniká pro kořen při prvním použití.
5. **P9:** test okna nad skutečným `backend` a dočasnou složkou. Urči, jak test počká na vlákna
   proxy (počítadlo rozdělané práce v obalu, nebo `wait_for`).
6. Workspaces: přidat výběrem složky, přejmenovat, odebrat, přeřadit. Uloženo v `store`.
7. Explorer: strom přes `ReadDir`, líně po složkách. Soubor se otevře jen ke čtení.
8. Sidebar, status bar i paleta ukazují jen to, co má skutečná data. Položka nebo režim palety
   přibude s fází, která ho zavádí (`>` a `:` hned, `@` ve fázi 3, `/` ve fázi 6, soubory a `#`
   ve fázi 8).
9. Start z `lapce/src/app.rs` (tag `floem-final`): načtení prostředí shellu, logování, obsluha
   pádu. Log a deník problémů do `~/.aigent/logs`.
10. Rozměry okna a šířky panelů se ukládají do `ui_state` a po startu obnoví.
11. `task build` a `task run` podle PoC, sloučené do taskfilů Aigentu.

**Nedělá se:** úpravy souborů, jediná instance přes socket, víc oken, nativní nabídka macOS.

**Hotovo, když**

- přidaný workspace přežije restart a jeho strom souborů odpovídá disku,
- soubor jde otevřít a přečíst,
- test: po ustálení a posunu času se okno nepřekreslí (klid),
- testy okna z PoC procházejí nad `mock_backend`.

**Stav: hotovo 29. 12. 2026.** Větve `rewrite/poc-crates`, `rewrite/store`, `rewrite/backend-proxy`
a `rewrite/workspaces`. Rozhodnutí jsou v [decisions.md](decisions.md), část „Přepis na gpui-kit“.

- **Ověřeno testem (505 testů):** workspace přežije nový start a jeho strom odpovídá disku, soubor
  jde přečíst, změna na disku se v okně ukáže, klid okna nad mockem i nad skutečným backendem,
  uložení a obnova okna, rozbitá i novější databáze, vadný profil shellu, všechny testy okna z PoC.
- **P9 vyšel:** volání backendu čeká samo, na události ze skutečných vláken čeká `wait_for`.
- **Jen ručně:** spuštění skutečné binárky nad dočasnou složkou, okno s chybou startu, výpis
  složky s 297 tisíci položkami.
- **Neověřeno:** oznámení o pádu na obrazovce, systémový výběr složky klikaný člověkem, druhý
  monitor a celá obrazovka, spuštění `Aigent.app` z Finderu.
- **Jinak, než plán čekal:** kit potřebuje tree-sitter 0.27, proto zvýraznění z `language` zmizelo
  už teď. Volání proxy čeká na odpověď a nevrací `Task`. Postranní panel má pevnou šířku.
  `cmd-p` do fáze 8 otevírá příkazy. Pluginy zapnula fáze 2.
- **Pro další fáze:** kdo spouští program (fáze 3, 6, 9), musí počkat na prostředí přihlašovacího
  shellu, `app::environment` na to zatím nemá signál.

### Fáze 2: editor

**Cíl:** soubor jde otevřít, upravit a uložit a nic se při tom neztratí.

**Čti:** příloha A.1, A.2 (celou, hlavně tabulky podle Zedu a pasti kitu), A.3, příloha B.

**Podle Zedu:** `language/src/buffer.rs`, `project/src/buffer_store.rs`, `fs/src/fs.rs`,
`text/src/anchor.rs`, `project/src/lsp_store.rs` (`on_buffer_edited`).

**Kroky**

1. Studium Zedu a zápis rozhodnutí podle tabulek v A.2. *Hotovo, viz „Model dokumentu podle Zedu“ v `docs/decisions.md`.*
2. **P1** (*vyšel*)**:** otevři soubor v editoru kitu, úpravy posílej do proxy (`InputEditsEvent` → `RopeDelta`
   → `Update` s revizí). Test: po sto náhodných úpravách je text v proxy (`GetOpenFilesContent`)
   shodný s textem editoru. S voltem `rust-analyzer` ověř, že přijde diagnostika a po úpravě
   sedí na správném místě. Výsledek zapiš, model dokumentu podle něj uprav.
3. (*hotovo, kroky 3 až 7*) `document`: entita dokumentu s cestou, editorem, uloženou verzí, razítkem disku, stavem
   (čistý, neuložený, konflikt). Neuloženost je porovnání verzí, ne příznak.
4. Uložení přes proxy (`Save` s revizí a razítkem). Odpovědi `SaveRefused` a `SaveBroken` ukaž
   uživateli, nic nepřepisuj potichu.
5. Změna na disku: čistý dokument se načte znovu jako úprava (historie zůstane), neuložený
   přejde do konfliktu s volbou „načíst z disku“ nebo „nechat moje“.
6. Kontrola kopie: každá úprava nese revizi. Při neshodě pošli proxy celý text.
7. Záložky editoru: editor na záložku, tečka u neuloženého, dotaz při zavření, `cmd-s`.
8. **P3** (*vyšel, kroky 8 až 10 hotové*)**:** registrace jazyků do kitu z tabulky `language` a ze stažených gramatik. Pravidla
   úprav (závorky, odsazení, komentáře) z téže tabulky.
9. **P8** (*změřeno, meze 5, 50 a 100 MB*)**:** změř velké soubory. Nad zjištěnou mezí otevři soubor jen
   ke čtení bez zvýraznění.
10. Hledání v souboru: panel kitu. Klávesy pro akce editoru, které je v kitu nemají.

**Nedělá se:** LSP (kromě P1), automatické uložení, formátování, víc editorů téhož souboru,
jiné kódování než UTF-8, code lens, přilepené hlavičky.

**Hotovo, když**

- test náhodných úprav z P1 prochází,
- testy: uložení, odmítnuté uložení, změna na disku u čistého i neuloženého dokumentu,
  zavření neuložené záložky,
- vrácení všech úprav zpět (undo) označí soubor zase jako čistý,
- v `docs/decisions.md` jsou rozhodnutí podle Zedu.

**Stav: hotovo 29. 12. 2026.** Větve `rewrite/document-sync`, `rewrite/document`
a `rewrite/languages`. Rozhodnutí jsou v [decisions.md](decisions.md), části „Model dokumentu podle
Zedu“ a „Přepis na gpui-kit“. `task checks:phase` prošla.

- **Ověřeno testem (662 testů):** úpravy nad skutečným editorem a proxy, uložení, odmítnuté
  a přerušené uložení, změna na disku u čistého i neuloženého dokumentu, zavření záložky a okna,
  vrácení úprav, jazyk s gramatikou načtenou za běhu, hledání a nahrazení.
- **Náhodné testy na konci fáze:** 10 000 pořadí úprav, uložení a změn na disku a 5 000 případů
  ostatních. Našly jeden případ, kdy bylo pravidlo testu přísnější než správné chování.
- **P1, P3 a P8 vyšly.** Gramatiku má 117 ze 122 jazyků. Nad 5 MB je soubor bez barev, nad 50 MB
  jen ke čtení, nad 100 MB se neotevře.
- **Jen ručně:** skutečný `rust-analyzer`, stažení skutečných gramatik, rychlost velkých souborů.
- **Neověřeno:** Quit z Docku a odhlášení v běžící aplikaci, opravdu plný disk, metody vstupu macOS
  při uložení během skládání znaku.
- **Text jde pořád ztratit** pádem aplikace, násilným ukončením a výpadkem proudu. Záloha
  neuložených textů v plánu není. Po ukončení uprostřed zápisu zbude vedle souboru kopie
  `<jméno>.aigent-copy`, aplikace na ni při startu neupozorní.
- **Omezení kitu:** dotaz na barvy se překládá na vlákně UI při otevření souboru, u nejhorších
  jazyků (C#, Verilog) asi čtvrt sekundy.

### Fáze 3: chat

**Cíl:** v aplikaci jde vést rozhovor s Claudem nad workspace.

**Čti:** 4.7, příloha A.17, A.18, A.22. `sidecar/README.md`, `sidecar/crate/src` a jeho
`examples/chat.rs`. PoC: `thread_view`.
Chování: `git show floem-final:crates/agent_ui/src/…` a `docs/agent-panel.md`.

**Kroky**

1. (*hotovo*) `backend` používá crate `claude-agent`: `Claude::start`, `open`, `conversations`. Claude Code
   si crate najde sám, jinou cestu dá `settings.toml`.
2. **P2** (*vyšel*)**:** jeden thread v okně: zpráva, stream odpovědi, dotaz na povolení.
3. (*hotovo*) Jeden `Claude` na účet, start prvním použitím, nový start po pádu, ukončení s aplikací.
   Rozhovor se otevírá hned s panelem threadu, ne až s první zprávou (doporučení z README:
   Claude Code startuje 0,1 až 0,5 s).
4. Převod zpráv (`claude_agent::Message`) na položky přepisu (text, úvaha, volání nástroje
   s výsledkem, subagent, konec tahu). Testy nad vzorky skutečných zpráv, které crate má
   v `tests/samples/*.jsonl`.
5. **P7** (*vyšel*)**:** přepis nad `TextView`, každá položka vlastní entita, seznam virtualizovaný, stream
   sbíraný do jednoho překreslení za 30 ms. Mermaid a matematika jako pluginy `TextView`.
6. (*hotovo*) Thready workspace jako záložky ve status baru (`conversations().list`), historie bez
   spuštění Claude (`conversations().messages`), nový thread, zpráva, zastavení (`interrupt`).
   Paleta v režimu `@`.
7. (*hotovo*) Povolení (`allow`, `allow_always`, `deny`) a otázky Clauda (`allow_with` s odpověďmi).
8. (*hotovo*) Model, effort a režim povolení (`set_model`, `apply_settings`, `set_permission_mode`).
   Zaplnění kontextu (`context_usage`).
9. (*hotovo*) Zpráva poslaná během tahu jde do fronty, jak to ukazuje PoC.
10. (*hotovo, projekt přijde ve fázi 7*) Přejmenování a archivace přes `conversations` (`rename`, `archive`, `unarchive`).
    `thread_meta`: projekt, nepřečteno, koncept zprávy.
11. (*hotovo*) Stav threadu (pracuje, čeká, selhal, dokončil nepřečteně) odvoď ze zpráv a ukaž na záložce.

**Nedělá se:** obrázky, zmínky souborů s našeptáváním, vrácení ke starší zprávě, větvení
rozhovoru, kvóta, víc účtů naráz.

**Hotovo, když**

- test s náhradou Clauda: zpráva, stream, povolení, zastavení, pád procesu se SDK a nový start,
- po restartu jsou thready ve status baru a historie se ukáže bez spuštění Claude,
- ručně se skutečným Claudem (na pokyn): rozhovor s úpravou souboru a povolením.

**Stav: hotovo 29. 12. 2026, kromě placeného zkoušení.** Větve `rewrite/transcript`,
`rewrite/claude-backend` a `rewrite/thread-controls`. Rozhodnutí jsou v [decisions.md](decisions.md).
`task checks:phase` prošla (696 testů).

- **Ověřeno testem s náhradou Clauda:** zpráva, stream, povolení ano, ne a natrvalo, víc dotazů
  naráz, otázky, zastavení, pád a nový start, thready a rozepsaný text po restartu, fronta, dotaz
  při ukončení, klid okna s otevřeným rozhovorem.
- **Ověřeno skutečným Claude Code proti napodobenému API:** soubory rozhovorů, jména, archiv,
  pokračování, schválení plánu, model a effort po restartu, `/compact` a `/context`.
- **Neověřeno:** skutečný model (pouští jen uživatel), start z Finderu, Quit z Docku s pracujícím
  threadem, formulář skutečného MCP serveru.
- **Zbývá:** cesta ke Claude Code z `settings.toml` přijde s nastavením ve fázi 11, místo pro ni je
  `ClaudeSettings::program`. `/model` napsaný jako zpráva model změní, tlačítko o tom neví.

### Fáze 4: změny a diff

**Cíl:** změny v kořenu jdou projít, potvrdit a zahodit.

**Čti:** příloha A.6, A.8. PoC: `sidebar/src/changes_panel.rs`, `diff_view`.

**Kroky**

1. (*hotovo, kroky 1 až 6*) Proxy: požadavek, který vrátí sjednocený patch mezi HEAD a pracovní kopií (text otevřeného
   bufferu má přednost před diskem) s celým souborem jako kontextem.
2. Panel změn nad stavem z proxy (`DiffInfo` přichází sám jako událost).
3. Diff komponentou kitu, sjednocený i ve dvou sloupcích. Klik na řádek otevře soubor na tom řádku.
4. Commit zaškrtnutých souborů, zahození změn souboru.
5. Značky změn v okraji editoru ze stejných hunků.
6. Z chatu: otevřít diff souboru, který agent změnil, a seznam souborů změněných tahem
   (logika z `agent_ui/src/changes.rs`).

**Nedělá se:** přijetí a zahození po hunkách, poznámky k řádkům pro agenta, psaní v diffu,
větve, push a pull.

**Hotovo, když**

- testy proxy: patch pro změněný, nový, smazaný a přejmenovaný soubor,
- test okna: změna → diff → commit → seznam je prázdný,
- diff se obnoví, když agent soubor změní.

**Stav: hotovo 29. 12. 2026.** Větve `rewrite/changes` a `rewrite/chat-changes`. Rozhodnutí jsou
v [decisions.md](decisions.md). Všechny testy prošly při sloučení, `task checks:full` poběží až po fázi 9.

- **Ověřeno testem:** patche všech druhů změn, zaškrtnutí, commit i s hooky a podpisem, zahození
  přes koš, značky v okraji, diff obnovený z disku, diff úpravy z chatu a seznam souborů tahu,
  živě i z historie.
- **Neověřeno:** přesun do skutečného koše macOS, skutečný Claude, rychlost velmi dlouhých
  rozhovorů s mnoha úpravami.
- **Omezení:** soubory změněné příkazem v Bashi chat nezná, jsou v panelu změn. Hook, který se při
  commitu zasekne, nejde z okna zastavit.

### Fáze 5: stránky

**Cíl:** znalosti workspace jdou číst v okně a agent se k nim dostane nástrojem.

**Čti:** 4.3 až 4.5, příloha A.20, A.22.

**Kroky**

1. **P4:** přečti šablonu MDX parserem, který používá kit (crate `markdown`), a získej strom
   s komponentami a jejich atributy. *Vyšel, kroky 1 až 5 jsou hotové, co se při nich rozhodlo, je
   v `docs/decisions.md`. Jak se šablona píše, říká [pages.md](pages.md).*
2. `store`: tabulka `record`, načtení schémat z `~/.aigent/schema`, pohled na každé schéma,
   zápis záznamu s kontrolou proti schématu. Pohledy nad tabulkami aplikace.
3. Spojení pro dotazy šablon: jen pro čtení, jeden `SELECT`, časový limit. Chyba dotazu se
   ukáže na místě komponenty i s textem dotazu.
4. `pages`: komponenty `Section`, `Table`, `List`, `Value`, `Details`. Každá má view a podobu
   v Markdownu. Text mezi komponentami kreslí `TextView`.
5. Pravidlo skrývání prázdných sekcí a stránek (4.5).
6. Strom stránek v sidebaru z front matter šablon (pořadí, titulek, ikona).
7. Živé změny: sledování `pages/` a `schema/`, překreslení po změně záznamů.
8. Nástroje pro čtení stránek (seznam, čtení, hledání) nabídnuté každému threadu jako `claude_agent::Tool`.
9. Dvě výchozí šablony přibalené k aplikaci, které se zkopírují do prázdné `pages/`: přehled
   workspace nad pohledy aplikace a ukázka nad jedním schématem. *Kroky 6 až 9 jsou hotové.*

**Nedělá se:** stránky projektu (fáze 7), komponenty grafu, stromu a akce, fulltextový index,
editor šablon v aplikaci.

**Hotovo, když**

- testy: dotaz s parametrem, chyba dotazu, odmítnutý zápis přes spojení šablon, záznam mimo
  schéma, skrytá sekce a skrytá stránka,
- test s náhradou Clauda: agent zavolá nástroj a dostane stránku jako Markdown,
- změna šablony nebo záznamu se v okně projeví bez restartu.

**Stav: hotovo 29. 12. 2026.** Kroky 6 až 9 a krok 6 fáze 7 jsou ve větvi `rewrite/pages-window`,
rozhodnutí na konci `docs/decisions.md`.

- **Ověřeno testem:** změna šablony, schématu a záznamu bez restartu, chyba v šabloně, skrytá stránka,
  výchozí šablony jen jednou, tři nástroje s náhradou Clauda i se skutečným Claude Code nad místní
  náhradou API, stránky workspace a projektu v okně a jeho klid.
- **Neověřeno:** rychlost nad velkými daty v okně.
- **Omezení:** stránka, která závisí na čase (`date('now')`), se sama nezmění. Hledání v panelu Pages
  hledá v titulcích, v textu stránek hledá jen nástroj Clauda. Záznamy zatím nic nezapisuje, přijde
  to s workflows (fáze 10).

### Fáze 6: terminál

**Cíl:** v okně jde psát příkazy podle zadání 2.5.

**Čti:** příloha A.9, příloha C (terminálové crates a licence).

**Kroky**

1. (*hotovo, kroky 1 až 7, krok 6 i pro soubory přes `includes`*) **P6:** `TerminalElement` nad `terminal::RawTerminal`: `prepaint` projde mřížku jednou, sloučí
   pozadí a vysází běhy stejného stylu, `paint` je přehraje. Změř rychlý výpis.
2. PTY přes proxy kořene (`NewTerminal`, `TerminalWrite`, `TerminalResize`, `TerminalClose`).
   Žádost o překreslení jde úlohou GPUI. Skrytý terminál se nepřekresluje.
3. Tabulky kláves z `terminal_view/src/data.rs` (tag `floem-final`) převedené na `Keystroke`:
   skoky a mazání po slovech a řádcích.
4. Spodní panel jako `DockArea`: záložky, tažení, rozdělení vodorovně i svisle, příkazy
   a klávesy pro rozdělení. Rozložení se ukládá do `ui_state` jako část `Layout`.
5. Výběr myší, kopírování, vložení, posun historie.
6. Úloha z Taskfile se pustí jako příkaz v nové záložce.
7. Omezená fronta výstupu, aby rychlý výpis nezaplnil paměť.

**Nedělá se:** hlášení myši programům, hledání, odkazy, IME, terminály pro ladění.

**Hotovo, když**

- testy tabulek kláves a testy okna: nová záložka, rozdělení, přesun záložky, zavření,
- ručně: `task build` jde pustit a číst, `vim` se vykreslí správně,
- rozložení terminálů přežije restart.

**Stav: hotovo 29. 12. 2026.** Větev `rewrite/terminal`. Rozhodnutí jsou v [decisions.md](decisions.md).
Všechny testy prošly při sloučení, `task checks:full` poběží až po fázi 9.

- **Ověřeno testem:** klávesy, mřížka s širokými znaky a výběrem, `/bin/sh` přes backend, záložky,
  rozdělení, přetažení, dotaz při zavření, rozložení po restartu, úlohy, klid okna.
- **Jen pohledem na obrázky:** rozdělení, barvy a skutečný `vim`.
- **Neověřeno:** `zsh` s profilem uživatele, skutečná klávesnice, `task build` v terminálu, světlý motiv.
- **Omezení:** klik nepřesune kurzor shellu, mrtvé klávesy nefungují (patří k IME).

### Fáze 7: projekty a worktrees

**Cíl:** práce jde rozdělit do projektů a worktrees podle modelu z `CLAUDE.md` PoC.

**Čti:** `CLAUDE.md` PoC (část „Model“), příloha A.8, A.21.

**Kroky**

1. (*hotovo, kroky 1 až 5*) `store`: tabulky `project` a `worktree`, sloupec projektu v `thread_meta`.
2. Worktrees: výpis čte `git2`, přidání a odebrání dělá program `git`, `git2` nepouští hooky.
3. Projekt: založit, přejmenovat, popsat, archivovat. Worktree: přidat, odebrat, přesunout k projektu.
4. Zařazení threadu podle `cwd`, přesun k projektu z panelu threadu, hlavní thread worktree.
5. Kořen nástrojů následuje otevřený thread. Výběr kořene ve status baru.
6. (*hotovo*) Šablony stránek projektu z `pages/projects/`, parametr `:project`.

**Nedělá se:** přesun threadu mezi workspaces, sdílení projektů.

**Hotovo, když**

- testy stavu z PoC pro model procházejí nad skutečným `store`,
- worktree vytvořený v aplikaci je vidět v `git worktree list` a naopak,
- Explorer, změny i terminál pracují nad worktree otevřeného threadu.

**Stav: hotovo 29. 12. 2026.** Kroky 1 až 5 ve větvi `rewrite/projects`, krok 6 ve větvi
`rewrite/pages-window`. Rozhodnutí jsou na konci `docs/decisions.md`.

- **Omezení:** zamčený worktree a worktree se submoduly se odebírá v terminálu. Přesunutý worktree
  (`git worktree move`) přijde o projekt, je znám podle složky. Přejmenovat větev okno neumí.

### Fáze 8: hledání a paleta souborů

**Cíl:** text i soubor jde v kořenu najít.

**Čti:** příloha A.7, A.14.

**Kroky**

1. (*hotovo, kroky 1 až 4*) Proxy: čítač zrušení patří dispatcheru, výsledky chodí po dávkách jako události, strop shod
   s příznakem „je toho víc“.
2. Panel hledání nad událostmi: prodleva 200 ms, velikost písmen, celé slovo, regex.
3. Paleta bez předpony: soubory kořene (seznam načtený jednou a obnovovaný událostmi
   sledování), fuzzy řazení z `text_util`, hledání mimo vlákno UI. Zápis `soubor:řádek`.
4. Paleta s předponou `#`: stejné hledání textu jako v panelu.

**Nedělá se:** nahrazení v souborech, symboly v paletě (fáze 9).

**Hotovo, když**

- testy proxy: dávky, strop, zrušení jen vlastního hledání,
- test okna: výsledek otevře soubor na řádku,
- hledání v repozitáři Aigentu ukáže první výsledky dřív, než doběhne.

**Stav: hotovo 29. 12. 2026.** Větev `rewrite/search`. Rozhodnutí jsou v [decisions.md](decisions.md).
Všechny testy prošly při sloučení, `task checks:full` poběží až po fázi 9.

- **Změřeno nad tímto repozitářem:** první výsledek za 3 až 10 ms, všechny do 73 ms. Jméno mezi
  100 tisíci soubory najde paleta za 7 až 66 ms.
- **Ověřeno testem:** dávky, strop, zrušení jen vlastního hledání, všechny shody řádku, neuložený
  text, výsledek otevře a vybere shodu, `soubor:řádek:sloupec`, nový soubor na disku.
- **Neověřeno:** hledání v Exploreru, spuštěná aplikace.
- **Omezení:** výsledky se po změně souborů samy neobnoví, hledá se po řádcích.

**Stav: hotovo 29. 12. 2026.** Větev `rewrite/search`. Rozhodnutí a naměřené časy jsou na konci
`docs/decisions.md`.

### Fáze 9: LSP

**Cíl:** Rust a TypeScript mají našeptávání, chyby a skok na definici.

**Čti:** příloha A.2, A.4, A.5, příloha B.

**Podle Zedu:** `project/src/lsp_store.rs`, `project/src/lsp_command.rs`, `lsp/src/lsp.rs`,
`project/src/debounced_delay.rs`, `language/src/diagnostic_set.rs`.

**Kroky**

1. Studium Zedu a zápis rozhodnutí: verze dokumentu u serveru, staré odpovědi, pořadí při
   uložení, start a konec serveru. *Hotovo.*
2. Volty: zkopíruj nainstalované do `~/.aigent/plugins` (ručně, jednou) a ověř start serveru.
   *Start ověřený nad kopií ve složce testu, do `~/.aigent` je zkopíruje uživatel.*
3. Převod typů mezi `lsp-types` 0.95 (proxy) a 0.97 (kit) a převod pozic (znaky ↔ UTF-16) na
   jednom místě. *Hotovo: do typů `domain` v `backend/src/language_server.rs`, z nich do kitu
   v `document/src/convert.rs`.*
4. Úložiště diagnostiky v `document`: posun s úpravami, vložení do editoru po každé úpravě. *Hotovo už od fáze 2.*
5. Adaptéry v pořadí: našeptávání a úryvky, hover, definice (i do jiného souboru), nápověda
   k parametrům, stejný symbol, akce kódu, přejmenování, inlay hints, sémantické tokeny. *Hotovo, sémantické tokeny
   nejdou přes trait kitu, viz [decisions.md](decisions.md).*
6. Požadavek jen pro nejnovější revizi, starší se ruší (`LspCancel`). *Hotovo.*
7. Panel problémů, seznam referencí, symboly dokumentu v paletě. *Hotovo, i se symboly projektu, implementacemi a definicemi typů.*
8. Formátování přes `replace_ranges`, volitelně při uložení. *Hotovo, při uložení je výchozí stav vypnuto.*
9. Server startuje s první záložkou souboru jazyka v kořenu a končí po zavření poslední,
   řádně přes `shutdown` a `exit`. Průběh serveru ve status baru nejvýš jednou za 100 ms. *Hotovo.*

**Nedělá se:** code lens, hierarchie volání, debugger, panel pluginů, instalace voltů z aplikace.

**Hotovo, když**

- testy se skriptovaným serverem: synchronizace, diagnostika po úpravách, stará odpověď se
  zahodí, konec serveru,
- ručně: `rust-analyzer` nad Aigentem a `typescript-language-server` nad `sidecar/src`,
- psaní v souboru s diagnostikou nebliká.

**Stav: hotovo 29. 12. 2026.** Větve `rewrite/lsp` a `rewrite/lsp-panels`. Rozhodnutí jsou
v [decisions.md](decisions.md). `task checks:full` prošla nad fázemi 4 až 9 bez stránek (895 testů,
náhodné testy se 100 tisíci vstupy).

- **Ověřeno testem:** skriptovaný server přes skutečné proxy pro každý druh dotazu, stará odpověď,
  zrušení, pád, start a konec, formátování i s pomalým serverem, v okně panel problémů, reference,
  symboly, přejmenování přes víc souborů a klid okna.
- **Ověřeno skutečnými servery** nad malými projekty: `rust-analyzer` a `typescript-language-server`
  přes pluginy uživatele.
- **Neověřeno:** velký projekt (Aigent, `sidecar/src`) a spuštěná aplikace.
- **Omezení:** problémy ukáže jen server, který běží, tedy až po otevření souboru jeho jazyka.

### Fáze 10: workflows

**Cíl:** workflow jde v aplikaci složit z bricks, pustit a sledovat.

**Čti:** 2.7, 4.6, příloha A.19. PoC: `workflow_view`.

**Kroky**

1. **P5:** dva kroky (fetch → agent) se schématy ze `~/.aigent/schema`: kontrola spojení při
   tvorbě a krok agenta se schématem předaným jako data. `Claude::run::<T>` dnes bere schéma
   z typu v Rustu (`sidecar/crate/src/task.rs`). Doplň tam variantu, která vezme JSON Schema
   jako hodnotu a vrátí JSON.
2. `workflow`: trait bricku (schéma nastavení, provedení), registr, bricks `agent` a `fetch`.
3. Brick agent: instrukce, stránky a sekce do kontextu podle identifikátoru (Markdown z `pages`),
   schéma výstupu, model, effort. Bez přístupu k nastavení počítače (`settingSources: []`).
4. Brick fetch: URL, zkušební spuštění při tvorbě, výběr částí regexem nebo cestou, napárování
   na výstup.
5. `store`: tabulky `workflow`, `run`, `run_step`.
6. Engine: souběh kroků, uložení stavu po každém kroku, zastavení, přerušené běhy po startu.
   Zprávy SDK kroku do `~/.aigent/runs/<běh>/<krok>.jsonl`.
7. Uložení výstupu kroku jako záznamů (`record`).
8. Editor workflow: seznam kroků s formulářem podle schématu nastavení, výběr vstupů jen
   z kompatibilních kroků, zkušební spuštění jednoho kroku. Graf z PoC jako pohled.
9. Běhy a Observatory z PoC nad daty enginu.

**Nedělá se:** další bricks, podmínky a smyčky, plánované spouštění, běh mimo proces aplikace.

**Hotovo, když**

- testy s náhradou Clauda: běh dvou kroků, nekompatibilní spojení odmítnuté při tvorbě, chyba
  kroku, zastavení, přerušený běh po startu,
- výstup běhu se objeví na stránce ze šablony,
- ručně (na pokyn): workflow se skutečným Claudem.

**Stav: hotovo 29. 12. 2026**, kromě ruční zkoušky se skutečným Claudem, tu pustí uživatel. Větve
`rewrite/run-schema`, `rewrite/workflow-engine` a `rewrite/workflow-ui`. Jak se workflow skládá, je ve
[workflows.md](workflows.md), rozhodnutí v [decisions.md](decisions.md).

- **Ověřeno testem:** běh dvou kroků, nekompatibilní spojení, chyba kroku, zastavení, přerušený běh po
  startu, omezení agenta na jeho složku, a v okně složení `fetch` a `agent` v editoru, běh s náhradou
  Clauda a jeho záznam na otevřené stránce. Běh dražší, než s čím uživatel souhlasil, engine odmítne.
- **Neověřeno:** skutečný model a skutečné ceny.
- **Omezení:** Claude hlídá strop ceny mezi tahy, takže ho poslední tah může přesáhnout. Zastavený ani
  přerušený běh nejde dokončit.

### Fáze 11: nastavení, klávesy, motivy

**Cíl:** aplikace jde nastavit bez úpravy kódu.

**Čti:** příloha A.15, A.16.

**Kroky**

1. `settings.toml`: výchozí hodnoty a uživatelský soubor, načtení po změně souboru.
2. Okno nastavení komponentou `Settings` kitu nad modelem `settings`.
3. `keymap.toml`: načtení do vazeb GPUI (jméno akce, klávesy, kontext), načtení po změně.
   Výchozí vazby převezmi z `defaults/keymaps-*.toml`.
4. Motivy ve formátu kitu ze `~/.aigent/themes`, výběr v paletě.
5. Ikony souborů: vlastní zdroj ikon nad ikonami kitu.
6. Pravidlo `button-tooltip` v `xtask` přepiš na tvary kitu.
7. Projdi starý seznam příkazů (`command.rs` na tagu `floem-final`) a doplň ty, které v nové
   podobě dávají smysl a chybí.

**Nedělá se:** editor kláves, editor barev motivu, nastavení na úrovni workspace v souboru.

**Hotovo, když**

- změna `settings.toml` a `keymap.toml` se projeví bez restartu,
- každá akce z palety má popisek a jde jí přiřadit klávesa,
- `task build` projde včetně všech pravidel `xtask`.

**Stav: hotovo 29. 12. 2026.** Větev `rewrite/settings`. Rozhodnutí jsou v [decisions.md](decisions.md), jak
se co nastaví, v [settings.md](settings.md).

- **Ověřeno testem:** hodnota uživatele nad výchozí, změna obou souborů v otevřeném okně (i na skutečném
  disku), rozbitý soubor, zápis s komentáři, odebraná a změněná klávesa, popisek a klávesa každého příkazu,
  motiv ze složky a jeho změna, ikony, `cmd-q` s neuloženým textem, automatické uložení, klid okna.
- **Neověřeno:** nabídka macOS, skrytí a minimalizace okna a otevření ve Finderu na skutečném systému,
  přepnutí systému mezi světlým a tmavým vzhledem.
- **Jinak, než plán čekal:** formát `keymap.toml` je nový, psaný pro GPUI. Starý měl jiná jména akcí i podmínky.

## 7. Cílový stav

Přepis je hotový, když platí všechno z tohoto seznamu.

**Základ**

- [ ] V repozitáři není Floem ani kód kolem bridge a ACP.
- [ ] `task build` projde: kontroly, formát, všechny testy, sestavení.
- [ ] Aplikace v klidu nic nepřekresluje a nespouští procesy, které nikdo nepoužívá.
- [ ] Všechna data aplikace jsou v `~/.aigent`. V TOML je jen nastavení a klávesy.

**Okno a IDE**

- [ ] Workspaces se spravují v aplikaci a přežijí restart.
- [ ] Soubor jde otevřít, upravit, uložit. Změna na disku ani odmítnuté uložení neztratí práci.
- [ ] Rust a TypeScript mají našeptávání, diagnostiku, definice, přejmenování a formátování.
- [ ] Změny jdou projít v diffu, potvrdit commitem a zahodit.
- [ ] Hledání v kořenu ukazuje výsledky průběžně. Paleta najde soubor, příkaz, projekt i thread.
- [ ] Terminál má záložky s tažením, rozdělení a pohyb po slovech a řádcích.

**Agent a znalosti**

- [ ] S Claudem jde vést rozhovor: stream, povolení, otázky, zastavení, fronta zpráv.
- [ ] Thready jsou záložky ve status baru, patří workspace, projektu nebo worktree a otevírají
      se v pravém panelu. Nástroje pracují nad kořenem otevřeného threadu.
- [ ] Stránky workspace a projektu se kreslí ze šablon MDX nad daty v SQLite. Prázdné sekce
      a stránky se nenabízejí.
- [ ] Agent čte stránky nástroji aplikace. Žádné generované soubory.
- [ ] Workflow jde složit z bricks `agent` a `fetch`, pustit, zastavit a sledovat v Observatory.
- [ ] Výstup workflow se ukládá jako záznamy a objeví se na stránkách.

## 8. Mimo rozsah

Tohle se v tomto plánu nedělá. Backend pro většinu z toho zůstává, takže se to dá doplnit potom.

| Oblast | Co se nedělá |
|---|---|
| Editor | code lens, přilepené hlavičky, minimapa, Vim, víc editorů téhož souboru, rozdělení editoru |
| Diff | přijetí a zahození po hunkách, poznámky k řádkům pro agenta, psaní v diffu |
| Chat | obrázky, zmínky s našeptáváním, vrácení ke starší zprávě, větvení, kvóta, víc účtů naráz |
| Terminál | hlášení myši, hledání, odkazy, IME |
| Git | větve, push, pull, historie, blame |
| LSP | hierarchie volání, instalace voltů z aplikace, panel pluginů |
| Stránky | graf, strom, akce, fulltextový index, editor šablon |
| Workflows | další bricks, podmínky, smyčky, plánování, běh mimo aplikaci |
| Aplikace | debugger, editor kláves, editor motivu, víc oken, jediná instance, Linux a Windows |
| Testy | hromadný přenos starých UI testů |

Rozhodnutí, která uživatel ještě může chtít udělat sám (dnes platí volba agenta z kapitoly 3):
R6 (psaní v diffu), R22 (kde běží engine), R24 (motivy), R25 (pluginy).

## 9. Orchestrace

Rozhodl uživatel 29. 12. 2026.

### 9.1 Kdo řídí

- Přepis řídí **orchestrátor: session Claude spuštěná ve složce `~/code/ade/aigent`**. Jen tam
  platí pravidla a hooky Aigentu a jen tam jdou nástrojem založit jeho worktree.
- Orchestrátor **odpovídá za splnění každé fáze**. Kód píšou agenti na pozadí, každý ve vlastním
  worktree. Orchestrátor zadává, dělá code review a slučuje do `main`.
- **Žádné zastávky.** Jede se od fáze 0 do kapitoly 7 bez čekání na uživatele. Co potřebuje
  rozhodnutí, rozhodne orchestrátor v nejlepším zájmu uživatele podle vize (kapitola 2) a zásady
  2.3. Každé takové rozhodnutí zapíše do `docs/decisions.md`: co, proč, co zamítl.
- Výjimka, kterou orchestrátor nepřekročí: placené běhy Clauda (`task test:e2e` a placené testy
  v `sidecar/`) pouští jen uživatel. Zůstanou ve zprávě jako neověřené.

### 9.2 Než se začne

1. Na `main` před přepisem vznikne lokální tag `floem-final`. Je to archiv stavu před přepisem.
2. Worktree a lokální větev `remove-acp` se odstraní bez sloučení. ACP mizí celé ve fázi 0.
3. Větve `agent-rewind` a `feat/markdown-html` zůstávají, jak jsou.
4. Před fází 1 ověř, že PoC v `~/code/ade/gpui` je commitnutý a jeho `task build` prochází.
   Odtud fáze 1 přebírá crates. Fáze 0 na PoC nečeká.

### 9.3 První krok: změnit pracovní postup Aigentu

Než začne cokoli jiného, balíček `rewrite/workflow` upraví repozitář tak, aby platil postup z 9.4
a všechno probíhalo lokálně (R30):

| Co | Jak |
|---|---|
| `.githooks/post-checkout` | posadí novou větev na lokální `main`, maže větve a worktree už sloučené do `main` |
| `.githooks/pre-commit` | `task checks:commit` |
| brána do `main` | tentýž hook: `task repo:setup` zastaví `git merge` před commitem a dokončí ho `git commit` |
| `.claude/settings.json` | worktree z lokálního `main` |
| `CLAUDE.md`, `docs/testing.md` | postup z 9.4 |

- Do `main` se nedostane větev, na které neprošly testy, a nikdo na ni nemusí pamatovat.
- Sloučení jsou za sebou, nikdy souběžně.
- Složení `checks:commit` smí orchestrátor upravit, když to zapíše do `docs/decisions.md`.
  Placené úlohy pouští jen uživatel.

### 9.4 Proces jednoho balíčku

Změnil uživatel 29. 12. 2026, aby přepis skončil dřív.

```mermaid
flowchart LR
    Z[zadání agentovi] --> W[worktree a větev z main]
    W --> P[práce a commity, hook je testuje]
    P --> K{code review orchestrátora}
    K -->|nesedí| P
    K -->|sedí| M[git merge a git commit: tentýž hook]
    M -->|padá| P
    M -->|projde| S[sloučeno v main, worktree a větev smazány]
```

1. **Nejvýš 2 agenti naráz**, model Opus se středním effortem, každý ve vlastním worktree.
2. **Překlad a testy běží vždy jen jedny** přes `.githooks/scripts/one-build.sh`. Ostatní čekají.
3. **Agent** před commitem nic nepouští, jen píše kód a testy. Commit ověří hook: formát, překlad
   a testy všeho, co mohla změna rozbít (žádné `--no-verify`). Když spadne, agent opraví všechno
   vypsané, každou spadlou věc ověří zvlášť a commit zopakuje, až projdou všechny. Neslučuje.
4. **Code review orchestrátora:** diff proti zadání balíčku, proti „Nedělá se“ a „Hotovo, když“
   fáze, proti zásadám z kapitoly 5 a rozhodnutím z kapitoly 3. Čte kód, ne jen zprávu agenta.
5. **Sloučení** po jednom v hlavní složce přes `git commit`, takže projde stejným hookem. Náhledy okna
   a rychlost měří orchestrátor.
6. **`task checks:full`** běží jen dvakrát: zhruba v polovině zbývající práce a na konci.

### 9.5 Balíčky

- Nejdřív to, co je potřeba k denní práci: fáze 4, 6, 8 a 9. Potom 7, 5, 10 a 11.
- Souběžně běží balíčky, které na sobě nestojí a mění pokud možno jiné crates.
- Zadání je krátké: jmenuje konkrétní části plánu a soubory, ne celé dokumenty.

Fáze 0:

| Větev | Rozsah | Kdy |
|---|---|---|
| `rewrite/workflow` | pracovní postup podle 9.3 a tento dokument jako `docs/plan.md` | první, sama, sloučená ručně |
| `rewrite/remove-floem` | kroky 2 až 5, 9 a 10 fáze 0: odstranit UI crates a bridge, očistit `proxy`, `rpc`, `settings`, `app_types`, přesunout test vrstev, upravit taskfily a pipeline na to, co zbylo | po `rewrite/workflow`, sama |
| `rewrite/home-dir` | krok 6: `paths` pod `~/.aigent`, `AIGENT_HOME` | po `remove-floem`, souběžně s další |
| `rewrite/sidecar` | kroky 7 a 8: kopie `claude-agent` do `sidecar/`, člen workspace, sestavení a kontroly v taskfilech | po `remove-floem`, souběžně s předchozí |

- `rewrite/remove-floem` mění i pipeline: úlohy UI testů starého okna (`test:ui`, `test:visual`)
  patří kódu, který mizí. Úlohy pro testy nového okna přidá fáze 1.

Další fáze: na začátku fáze zapíše orchestrátor její balíčky do této kapitoly (větev, rozsah,
pořadí) a sloučí to s prvním balíčkem fáze. Návrh pro fázi 1:

| Větev | Rozsah | Kdy |
|---|---|---|
| `rewrite/poc-crates` | kroky 1 a 11: přenos crates z PoC, komentáře do angličtiny (pravidlo Aigentu), testy okna nad `mock_backend` jako součást pipeline, `task run` | první, sama |
| `rewrite/store` | krok 2: crate `store` | souběžně s další |
| `rewrite/backend-proxy` | kroky 3 až 5: proud událostí v `Backend`, obal nad proxy, pokus P9 | souběžně s předchozí |
| `rewrite/workspaces` | kroky 6 až 10: workspaces v aplikaci, Explorer, start, uložení okna | poslední |

Fáze 2:

| Větev | Rozsah | Kdy |
|---|---|---|
| `rewrite/document-sync` | kroky 1 a 2: studium Zedu, pokus P1, jádro synchronizace editoru s proxy | první |
| `rewrite/document` | kroky 3 až 7: stav dokumentu, uložení, změna na disku, dokument na záložku, `cmd-s`, dotaz při zavření. Editor se odemkne až s tím vším naráz | po `document-sync` |
| `rewrite/languages` | kroky 8 až 10: jazyky do kitu (P3), velké soubory (P8), stahování gramatik z tagu, hledání v souboru, klávesy editoru | po `document` |

Fáze 3 a 4:

| Větev | Rozsah | Kdy |
|---|---|---|
| `rewrite/transcript` | fáze 3, kroky 4 a 5: zprávy na položky přepisu, přepis (P7) | souběžně s `document` |
| `rewrite/claude-backend` | fáze 3, kroky 1 až 3, 6, 10 a 11: Claude v backendu (P2), thready, historie, stavy | po `transcript` |
| `rewrite/thread-controls` | fáze 3, kroky 7 až 9: povolení, otázky, model, effort, režim, kontext, fronta, dotaz při ukončení | po `claude-backend` |
| `rewrite/changes` | fáze 4, kroky 1 až 5: patch, panel změn, diff, commit, zahození, značky v okraji | po `languages` |
| `rewrite/chat-changes` | fáze 4, krok 6: diff a změněné soubory z chatu | po `thread-controls` a `changes` |

### 9.6 Zadání pro agenta

Agent zná jen to, co dostane v zadání. Každé zadání obsahuje:

| Část | Obsah |
|---|---|
| Cíl | jedna věta: co má po balíčku platit |
| Větev | jméno z 9.5, stojí na lokálním `main` |
| Čti | části `docs/plan.md` (fáze, kapitoly 3 až 5, přílohy), soubory v repozitáři, případně místa v Zedu, v `~/code/ade/gpui` a v `~/code/ade/claude-agent` |
| Kroky | čísla kroků fáze, které balíček plní |
| Nedělá se | seznam z fáze a hranice vůči souběžnému balíčku |
| Hotovo, když | kritéria z fáze, která se balíčku týkají, a `task checks` zelený |
| Zákazy | žádné sloučení, žádný push, žádné `--no-verify`, žádný placený běh Clauda, nic mimo worktree |
| Zpráva | co změnil, co rozhodl mimo zadání, co je ověřené testem, co jen ručně, co vůbec |

### 9.7 Zpráva po fázi

Orchestrátor po posledním balíčku fáze zapíše do `docs/plan.md` pod fázi stav:
datum, sloučené větve, co je ověřené testem, co jen ručně, co vůbec, a odkazy na rozhodnutí
v `docs/decisions.md`. Uživateli pošle krátkou zprávu a pokračuje další fází.

### 9.8 Jak začít

Uživatel vloží tento dokument do repozitáře Aigentu jako `plan.md`, spustí tam Claude a řekne mu,
ať podle něj řídí přepis. Orchestrátor pak:

1. Přečte kapitoly 1 až 9. Přílohy čte až s fází, která na ně odkazuje.
2. Splní podmínky z 9.2.
3. Udělá první krok z 9.3 (balíček `rewrite/workflow`).
4. Jede fáze 0 až 11 v pořadí, balíček po balíčku podle 9.4, dokud neplatí celý seznam
   v kapitole 7.
5. Na konci pošle uživateli zprávu: co je hotové, co je ověřené testem, co jen ručně, co vůbec
   (hlavně placené běhy Clauda), a seznam rozhodnutí z `docs/decisions.md`.

## Příloha A: rozbor částí Aigentu

U každé části: co Aigent má dnes, jak se jí přechod dotkne a verdikt. Rozbor vznikl čtením kódu
před zadáním z kapitoly 2. Kde se s ním rozchází, platí kapitoly 2 až 6.

**Verdikty**

| Verdikt | Co znamená |
|---|---|
| **Zůstává** | Kód se převezme, jak je. Floem v něm není. |
| **Upravit** | Logika zůstane, vymění se typy nebo místo, kudy teče stav. |
| **Přepsat** | Chování se zachová, kód vznikne znovu nad GPUI. Starý kód slouží jako zadání. |
| **Nahradit kitem** | Vlastní kód zmizí, práci převezme komponenta kitu. |
| **Odložit** | Do první verze nepatří. Backend zůstane, UI se dopíše později. |
| **Zahodit** | Přechod by stál víc, než co funkce dává, nebo ji nový návrh nepotřebuje. |


### A.1 Textové jádro: rope, buffer, úpravy

**Dnes**

- `floem_rope` (6 586 řádků, fork xi-rope): rope, `RopeDelta` (rozdíl dvou textů), intervaly.
- `floem-editor-core` (11 655 řádků): buffer s historií, výběry, kurzor, výčty příkazů a pohybů.
- Oba crates leží v repozitáři Floemu, ale na `floem`, okně ani vykreslování nezávisí. Jediná
  vazba je jeden řádek za volitelným feature `style`.
- `buffer` (707 řádků): dokument na straně proxy, hlídané uložení, razítko disku.
- `encoding` (141 řádků): převod pozic UTF-8 ↔ UTF-16 pro LSP.

**Dopad**

- Editor z kitu má vlastní text (`ropey::Rope`) a vlastní historii úprav. Na straně UI tedy
  `floem-editor-core` končí: buffer, výběry, kurzor i pohyby řeší kit.
- Na straně proxy rope zůstává. Proxy drží kopii každého otevřeného souboru a dostává úpravy jako
  `ProxyNotification::Update { path, delta: RopeDelta, rev }`.
- Kit hlásí každou úpravu událostí `InputEditsEvent` (rozsah v bajtech a text po úpravě). Z ní
  jde `RopeDelta` složit jedním voláním. To je celý most mezi dvěma ropy.
- Výčty příkazů (`EditCommand`, `MoveCommand`, `FocusCommand`) z `floem-editor-core` používá
  crate `command`. Nahradí je akce GPUI (A.15).

**Verdikt**

| Část | Verdikt |
|---|---|
| `floem_rope` v `rpc`, `proxy`, `plugin_host`, `buffer` | **Zůstává** jako datový typ |
| `buffer`, `encoding` | **Zůstává** |
| `floem-editor-core` na straně UI | **Zahodit** (nahradí kit) |
| `floem-editor-core` na straně proxy (`RopeText` v `psp.rs`) | **Zůstává** |
| převod `InputEditsEvent` → `RopeDelta` | nový kód, desítky řádků |

### A.2 Editor

**Dnes**

- Crate `editor`, 13 578 řádků: `Doc` (36 polí, 22 signálů), `EditorData`, vlastní `EditorView`.
- Stojí na modulu `views/editor` Floemu (13 899 řádků): vizuální řádky, zalamování, cache
  rozvržení, pohyb kurzoru, kreslení textu a výběru.
- V crate je asi 960 čtení a zápisů signálů, 34 efektů a 24 míst, kde odpověď z jiného vlákna
  přichází přes `create_sender`.
- Bez Floemu je v něm jen 15 % (tabulky řádků diffu, index diagnostiky, typy pro sbalování).

Co editor umí dnes a co umí editor v kitu:

| Funkce | Aigent | Kit | Po přechodu |
|---|---|---|---|
| Víc kurzorů, další výskyt | ano | ano, navíc sloupcový výběr | hotové, doplnit klávesy |
| Historie úprav | ano (revize xi) | ano (transakce, slučování) | hotové |
| Automatické závorky, odsazení | ano | ano, podle jazyka a kontextu | hotové, pravidla dodat pro každý jazyk |
| Komentování řádků | ano, token z tabulky jazyků | ano, ale tabulka je natvrdo v kitu | **(ověřit)** jazyky mimo tabulku |
| Sbalování | **neaktivní** (kód je, není zapojený) | ano, z tree-sitteru | lepší než dnes, doplnit příkazy a klávesy |
| Zalamování | ano | ano, 4 ms na snímek, kotva nahoře | hotové |
| Vodítka odsazení, bílé znaky, aktivní řádek | ano | ano | hotové |
| Párování závorek | ano | ano (do 100 kB) | hotové |
| Barevné závorky podle hloubky | ano | ne | **Zahodit**, případně později dekoracemi |
| Hledání a nahrazení v souboru | ano, na pozadí | ano, ale synchronně nad kopií celého textu | hotové, u velkých souborů riziko (A.7) |
| Našeptávání, úryvky, inline návrh | ano | ano (jen UI) | adaptér na proxy |
| Hover, definice, přejmenování, akce kódu | ano | ano (jen UI, v jednom dokumentu) | adaptér, přechod do jiného souboru řeší aplikace |
| Nápověda k parametrům | **ne** (RPC je, UI chybí) | ano | přibude |
| Stejný symbol, sémantické tokeny, inlay hints | ano | ano, s omezeními (A.4) | adaptér |
| Vlnovky diagnostiky | ano | ano, ale **každá úprava je smaže** | aplikace je drží a vrací (A.4) |
| Text chyby na konci řádku (error lens) | ano | ne | přes inlay hints **(ověřit)**, jinak zahodit |
| Code lens | ano | ne | **Odložit**, bez forku jen jako ikona v okraji |
| Přilepené hlavičky bloků | ano (8 jazyků) | ne | **Zahodit** |
| Drobečky | ano | komponenta `Breadcrumb` | přepsat nad symboly dokumentu |
| Značky změn proti HEAD v okraji | ano | ano (`GutterDecoration`) | hotové, data z diffu (A.6) |
| Breakpointy v okraji | ano | zobrazení ano, klik ne | vlastní posluchač myši a `hit_test` |
| Značky na posuvníku | ano | ano (overview ruler) | hotové |
| IME | ano | ano | hotové |
| Minimapa, Vim, tažení výběru | ne | ne | beze změny |
| Stejný soubor ve dvou editorech | ano | **ne**, každý editor má vlastní text | pravidlo: jeden soubor = jedna záložka |
| Velké soubory | bez zvláštního režimu | jen viditelné řádky, dlouhé řádky po oknech, parsování nad 256 kB na pozadí | lepší než dnes |
| Kódování | jen UTF-8, jiné jen ke čtení | neřeší | zůstane v `buffer` |
| Konce řádků | zachová, při uložení sjednotí | zachová CRLF | výběr v status baru přepsat |

**Dopad**

- View, kreslení, rozvržení, pohyb kurzoru, výběr: vše zmizí a dělá to kit. To je 4 600 řádků
  v `editor` a celých 13,9 tisíce řádků z Floemu.
- Logika nad signály (7 300 řádků v `doc.rs`, `editor.rs` a dalších) se přepíše jako **model
  dokumentu** nad `EditorState`. Obsahuje pravidla, která kit nemá a mít nebude:
  - cesta, neuložené změny, uložení s kontrolou razítka disku (`Save`, `SaveRefused`, `SaveBroken`),
  - reakce na změnu souboru na disku,
  - automatické uložení po prodlevě, formátování při uložení,
  - posílání úprav do proxy,
  - úložiště diagnostiky a její posouvání s úpravami,
  - zahazování starých odpovědí podle revize.
- Editor v kitu nejde rozšířit děděním: kreslicí prvek `TextElement` je soukromý a režim editoru
  je uzavřený trait. Jde jen to, na co má kit háčky (vlastní zvýrazňovač, dekorace, poskytovatelé
  LSP, vlastní okraj, překryvy podle geometrie řádků).
- Co mění rozvržení textu (řádky s obsahem mezi řádky kódu, přilepené hlavičky, druhý pohled na
  stejný buffer), bez forku nejde. Fork znamená vendorovat `gpui-base` i `gpui-component`
  (92 tisíc řádků) a udržovat rozdíl. To za code lens a hlavičky nestojí.
- Na straně kitu je potřeba dopsat: klávesy pro akce, které je nemají (`ToggleComments`,
  přesun řádků, `GoToDefinition`, `Rename`, `ShowCompletions` a další), příkazy pro sbalování,
  skok na řádek.

**Model dokumentu: co si vzít ze Zedu** (2.4)

Tohle je nejcitlivější část přepisu. Chyba v ní znamená ztracenou práci uživatele (přepsaný
soubor, zahozené úpravy) nebo server, který vidí jiný text než editor. Před návrhem každé řádky
tabulky se čte příslušné místo v Zedu a zapíše se rozhodnutí (kapitola 5, bod 3).

Co je v Zedu vidět už teď (ověřeno čtením uvedených míst):

| Otázka | Jak to dělá Zed | Kde | Co z toho plyne pro nás |
|---|---|---|---|
| Kdy je soubor „neuložený“ | porovnává verzi textu s verzí při posledním uložení, ne příznak nastavený úpravou. Vrácení změn zpět tedy soubor zase vyčistí | `language/src/buffer.rs`, `is_dirty` | model drží „uloženou verzi“, ne `bool` |
| Kdy je konflikt s diskem | disk má novější čas než poslední uložení **a zároveň** existují neuložené úpravy | tamtéž, `has_conflict` | bez neuložených úprav se soubor tiše načte znovu, s nimi se uživatel musí rozhodnout |
| Soubor se změnil na disku | buffer dostane nový stav souboru a sám ohlásí, že je potřeba načíst znovu | tamtéž, `file_updated`, `BufferEvent::ReloadNeeded` | změna na disku je událost modelu, ne věc view |
| Načtení znovu | je to úprava jako každá jiná: spočítá rozdíl a aplikuje ho, takže zůstane historie i kurzor | tamtéž, `reload`, `did_reload` | nenahrazovat celý text (`set_value` v kitu maže historii) |
| Co vidí jazykový server | pro každý buffer a **každý server zvlášť** se drží řada snímků textu s číslem verze. `didChange` se staví z úprav od posledního snímku poslaného tomu serveru | `project/src/lsp_store.rs`, `on_buffer_edited`, `buffer_snapshots` | odpověď serveru nese verzi, podle snímku se dá převést na dnešní text |
| Pozice pro LSP | vlastní typ pozice v jednotkách UTF-16 vedle bajtové | `rope/src/point_utf16.rs` | převod na jednom místě v adaptéru, ne roztroušeně |
| Změna konců řádků | po změně pošle serveru celý text, protože vnitřně drží text s `\n` | `on_buffer_edited` | nás tahle past nečeká, ani kit, ani proxy konce řádků nemění (ověřeno). Jen Enter v kitu vždy vloží `\n` |
| Diagnostika ze sestavení | čeká 1 s klidu, než ji přijme za hotovou | `lsp_store.rs`, `DISK_BASED_DIAGNOSTICS_DEBOUNCE` | diagnostiku z `cargo check` nezobrazovat po kouskách |
| Průběh serveru | do UI nejvýš jednou za 100 ms | tamtéž, `SERVER_PROGRESS_THROTTLE_TIMEOUT` | status bar se nemá překreslovat s každou zprávou |

Otázky, na které má studium odpovědět před návrhem (zatím nečteno):

| Otázka | Kde hledat |
|---|---|
| Jak se rozsahy (diagnostika, výsledky serveru) drží na místě při úpravách: kotvy místo čísel řádků | `text/src/anchor.rs`, `language/src/diagnostic_set.rs` |
| Jak se pozná, že odpověď serveru patří ke staré verzi, a co se s ní udělá | `project/src/lsp_command.rs`, `lsp_store.rs` |
| Pořadí při uložení: formátování, akce při uložení, zápis, `didSave` | `project/src/lsp_store.rs`, `buffer_store.rs` |
| Jak se zapisuje soubor, aby pád nezanechal půlku souboru | `fs/src/fs.rs` |
| Kdo vlastní buffery a kdy buffer zaniká | `project/src/buffer_store.rs` |
| Start, restart a ukončení serveru, co se stane s rozdělanými požadavky | `lsp/src/lsp.rs`, `lsp_store.rs` |
| Zpoždění a slučování požadavků po úpravě | `project/src/debounced_delay.rs` |
| Úprava ve více souborech naráz (přejmenování) a její vrácení | `project/src/lsp_store.rs` |
| Rozdíl proti HEAD: kdy se přepočítává a na jakém vlákně | `buffer_diff/src/buffer_diff.rs` |
| Sledování souborů a jejich stav vůči disku | `worktree/src/worktree.rs` |

Rozdíly, které Zed řešit nemusí a my ano:

- Text je na dvou místech: v editoru kitu (`ropey`) a v kopii proxy (`floem_rope`). Zed má jeden
  buffer. Je potřeba kontrola, že se kopie nerozešly: číslo revize v každé úpravě a při neshodě
  poslat celý text.
- Kit maže diagnostiku při každé úpravě a neumí kotvy pro vlastní data. Posouvání rozsahů si
  model dokumentu dělá sám z `InputEditsEvent`.

**Pasti editoru v kitu**

| Past | Důsledek | Co s tím |
|---|---|---|
| Posun řádku (`MoveLineDown`) s kurzorem mezi `\r` a `\n` dá kurzor za konec textu, další písmeno je panika | pád okna. Klávesou se tam kurzor nedostane, jen když se samotné `\r` napíše těsně před `\n`, třeba ze schránky | chyba kitu 1.2.0. Dokument kurzor z takového místa vrací před `\r` a z místa za koncem na konec, dřív než přijde další klávesa (`mend_carets`) |
| `replace_ranges` nechá kurzor na konci každé úpravy a redo je všechny vrátí | po načtení z disku by se psalo na víc místech | úpravy a výběr do jedné skupiny (`begin_undo_group`), výběr před ní přepočítat |
| `Editor::readonly` a `set_readonly` | `readonly` prvku přepíše při každém vykreslení nastavení stavu | nastavovat obojí stejně |
| Kurzor bliká bez konce a každé bliknutí kreslí okno | okno nikdy není v klidu | `cursor_blink` s `with_idle_timeout`, nastavit přes `Theme::update` |
| Editor, který není vykreslený, si nechá focus | klávesy okna nic neudělají | `FileView` focus předá dál, nebo ho pustí |
| Mrtvá klávesa mění text bez `InputEditsEvent` a na konci hlásí výměnu celého dokumentu | po každém `ě` by šel serveru celý text | dokument porovná texty a pošle jen rozdíl |
| Každá úprava smaže diagnostiku | vlnovky by při psaní blikaly | držet je v modelu dokumentu, po každé úpravě posunout a vložit znovu |
| Otevřené hledání projde při každém stisku celý text na vlákně UI | u souboru v megabajtech se psaní zadrhne | nad určitou velikost hledat vlastním kódem na pozadí (`searchable(false)` nechá zkratku probublat) |
| `value()` vyrobí celý text jako `String` | drahé při každém volání | číst `text()` (rope) a `InputEditsEvent` |
| `Position.character` počítá znaky, ne jednotky UTF-16 | chybné pozice u znaků mimo BMP | převod v adaptéru, `encoding` to umí |
| `apply_lsp_edits` aplikuje úpravy postupně na už změněný text | formátování se rozjede | použít `replace_ranges` |
| Sémantické tokeny, inlay hints a barvy se ptají na celý dokument 100 ms po každé úpravě | zátěž jde na server | v adaptéru držet poslední odpověď a ptát se jen na změněnou revizi |
| Dokumentace kitu říká „do 50 tisíc řádků“ | horní mez není ověřená | změřit na skutečném velkém souboru **(ověřit)** |

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `editor/view.rs`, `gutter.rs`, `text_area.rs`, `text_input.rs` | 3 561 | **Nahradit kitem** (`Editor`, `Input`) |
| modul `views/editor` Floemu | 13 899 | **Nahradit kitem** |
| `editor/doc.rs`, `editor.rs`, `editors.rs`, `completion_ext.rs`, `symbol.rs` | 7 340 | **Přepsat** jako model dokumentu a adaptéry |
| `editor/diagnostics.rs` | 166 | **Upravit** (z 90 % čistá logika) |
| `editor/diff*.rs`, `first_line.rs` | 2 472 | **Zahodit** (A.6) |
| `completion` | 602 | **Upravit**: filtrování zůstane, stav přepsat |
| `find` | 375 | **Nahradit kitem** |
| `text_util` (fuzzy, parser úryvků) | 366 | **Zůstává** (fuzzy pro paletu, úryvky řeší kit) |

### A.3 Syntaxe a jazyky

**Dnes**

- `language` (4 940 řádků, bez Floemu): tree-sitter 0.22, tabulka 128 jazyků (přípony, odsazení,
  komentáře), zvýraznění podle Helixu s vloženými jazyky.
- Gramatiky jsou dynamické knihovny a dotazy soubory `.scm`. Obojí se stahuje při startu
  z vydání `lapce/tree-sitter-grammars`. V binárce není žádná gramatika.
- Parsuje se na rayonu, vždy jeden běh na dokument, úpravy mezitím se řadí. Výsledek jsou jména
  rozsahů, barvy se dosazují až v UI.

**Dopad**

- Editor v kitu potřebuje zvýrazňovač, který implementuje jeho trait `InputHighlighter`. Kit má
  vlastní nad tree-sitterem 0.27: přírůstkové parsování, vložené jazyky, dotaz jen na viditelnou
  část, texty nad 256 kB mimo vlákno UI.
- Kit má přeložených 35 gramatik za feature flagy a JSON. Dalších 93 jazyků z tabulky Aigentu
  by zmizelo, pokud se nezaregistrují za běhu.
- Registrace za běhu existuje: `LanguageRegistry::register(jméno, GrammarConfig::new(jméno,
  tree_sitter::Language, vložené jazyky, highlights, injections, locals))`. Stažená knihovna
  dává právě `tree_sitter::Language` a soubory `.scm` jsou texty dotazů.
- Tree-sitter 0.27 umí načíst gramatiky od ABI 13. Stažené gramatiky by tedy měly jít použít
  **(ověřit)** pokusem na třech jazycích, včetně toho, jak se jména zachycení z dotazů Lapce
  trefí do 41 barev motivu kitu (tečkovaná jména padají na předponu, `keyword.modifier` → `keyword`).
- Pravidla úprav (páry závorek, odsazení) má kit zvlášť (`set_language_config`). Naplní se
  z tabulky jazyků.

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `language/mod.rs`: tabulka jazyků, načítání knihoven a dotazů | 2 128 | **Upravit**: výstupem je registrace do kitu |
| stahování gramatik (`lapce/src/app/grammars.rs`) | – | **Zůstává** |
| `syntax/` (zvýraznění, plánování parsování, závorky) | 2 416 | **Nahradit kitem**, odpadne i kód pod MPL |
| `lens.rs` (neaktivní) | 304 | **Zahodit** |
| `style.rs` | 75 | **Zahodit** |

Záložní cesta, kdyby registrace za běhu nevyšla: vlastní `InputHighlighter` nad dnešním
`syntax/`. Kit to dovoluje bez forku, jen se pak neuplatní jeho práce na pozadí.

### A.4 LSP

**Dnes**

- Klient je v `plugin_host` (`lsp.rs`, `psp.rs`, `plugin_host.rs`), `lsp-types` 0.95 z forku Lapce.
  S Floemem má společné jen typy rope.
- Server se spustí **jen** tehdy, když o to požádá WASI plugin (`host/startLspServer`). Jiná
  cesta není: žádné nastavení ani vestavěný seznam serverů.
- Zapojeno asi 25 funkcí. Chybí: diagnostika na vyžádání, `workspace/configuration`,
  `applyEdit`, `executeCommand`, operace se soubory, formátování rozsahu, odchozí volání.
- Server se ukončuje zabitím procesu, bez `shutdown` a `exit`.
- UI po každé úpravě pošle bez prodlevy požadavky na inlay hints, sémantické tokeny, code lens
  a symboly. Staré odpovědi se zahodí podle revize, ale server je stejně spočítá.

**Dopad**

- Klient zůstane. Mění se jen strana UI: místo signálů v `doc.rs` a `editor.rs` vznikne deset
  adaptérů, které implementují traity kitu a ptají se proxy.

| Trait kitu | Požadavek proxy | Poznámka |
|---|---|---|
| `CompletionProvider` | `Completion`, `CompletionResolve`, `GetInlineCompletions` | dnes odpověď chodí jako oznámení s `request_id` |
| `HoverProvider` | `GetHover` | 150 ms prodleva v kitu |
| `DefinitionProvider` | `GetDefinition` | cíl v jiném souboru otevírá aplikace (`show_document`) |
| `CodeActionProvider` | `GetCodeActions`, `CodeActionResolve` | úpravu ve více souborech aplikuje aplikace, logika je ve `workspace_edit.rs` |
| `RenameProvider` | `PrepareRename`, `Rename` | totéž |
| `SignatureHelpProvider` | `SignatureHelp` | dnes bez UI, přibude |
| `DocumentHighlightProvider` | `GetDocumentHighlight` | |
| `DocumentRangeSemanticTokensProvider` | `GetSemanticTokens` | kit ignoruje modifikátory, nemá delty |
| `InlayHintProvider` | `GetInlayHints` | bez tooltipů a příkazů |
| `DocumentColorProvider` | – | Aigent nemá, vynechat |

- Co kit nemá a dopíše se jako panely a seznamy nad stejnými požadavky: reference, implementace,
  typy, symboly dokumentu a workspace, hierarchie volání, panel problémů, formátování, code lens.
- **Verze `lsp-types` se liší** (0.95 v Aigentu, 0.97 v kitu). Jsou to pro překladač různé typy.
  Zvednout verzi v `plugin_host` naráží na `psp-types` z Lapce. Jednodušší je převod na hranici
  adaptéru **(ověřit)**, jakou cestou: přes `serde_json::Value`, nebo ručním mapováním.
- Kódování pozic: kit počítá znaky, servery UTF-16. Převod patří do adaptéru.
- Diagnostika přichází z proxy jako oznámení `PublishDiagnostics`. Model dokumentu ji drží,
  při úpravě posune (dnes to dělá `doc.rs`) a po každé úpravě vloží do editoru znovu.

**Podle Zedu** (2.4): synchronizace dokumentu se serverem, verze a zahazování starých odpovědí,
uložení a životní cyklus serveru se navrhují podle tabulek v A.2. Klient v `plugin_host` dnes
posílá přírůstkovou změnu jen pro jednoduché vložení nebo smazání, jinak celý text. Zed staví
změnu z úprav od posledního snímku. Od P1 posílá i proxy všechny úpravy po částech, celý text jen
tam, kde by server mohl místo pochopit jinak.

**Co při přepisu opravit** (strana UI se píše znovu, takže to nic navíc nestojí)

- Po úpravě neposílat čtyři požadavky hned. Kit už čeká 100 ms, adaptér navíc pošle jen
  požadavek pro nejnovější revizi a předchozí zruší (`LspCancel` v `rpc` existuje).
- Servery ukončovat přes `shutdown` a `exit`.
- Jazykový server běží na kořen. Víc worktrees znamená víc instancí `rust-analyzer`, každá
  v gigabajtech paměti. Pravidlo: server startuje s první otevřenou záložkou souboru v kořenu
  a končí chvíli po zavření poslední.

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `plugin_host` (klient LSP, PSP, katalog) | 8 614 | **Zůstává** |
| požadavky a odpovědi v `rpc` | 4 277 | **Zůstává** |
| toky LSP v `editor/doc.rs`, `editor.rs` | asi 2 500 **(odhad)** | **Přepsat** jako adaptéry |
| `workbench/workspace_edit.rs`, `code_lens.rs` | 498 | **Zůstává** (čistá logika) |
| panely referencí, symbolů, volání, problémů | 1 327 | **Přepsat** nad `List` a `Tree` kitu |
| popovery našeptávání, hoveru, akcí, přejmenování (`lapce/app.rs`) | asi 400 | **Nahradit kitem** |

### A.5 Pluginy

**Dnes**

- „Volty“ Lapce: složka s `volt.toml` a modulem `.wasm`, běží ve wasmtime 48. 8 614 řádků
  společně s LSP, 66 testů. Bez Floemu.
- Uživatel má 7 voltů: rust, typescript, json, toml, yaml, markdown, ikony.
- Na pluginech visí každý jazykový server, každý debugger a motivy z pluginů.

**Dopad**

- Na hostitele pluginů přechod nesahá. Přepíše se jen UI: panel pluginů (471 řádků), stránka
  pluginu (343), data (770).
- Riziko je mimo přechod: registr `plugins.lapce.dev` a `psp-types` patří cizímu projektu.

**Verdikt:** hostitel **Zůstává**, UI **Odložit** (nainstalované pluginy fungují i bez panelu).
Později zvážit přímé spuštění serveru z nastavení, `LspClient::start` má dnes jediného volajícího.

### A.6 Diff

**Dnes**

- Dva plné editory vedle sebe, rozdíl po řádcích (`rope_diff`), bez slovních rozdílů.
- Skryté nezměněné řádky s rozbalením po deseti, obě strany se posouvají jako jedna.
- Strana s pracovní kopií jde upravovat.
- 2 472 řádků v `editor` a 98 UI testů.
- Text z HEAD dodá proxy (`BufferHead`), rozdíl se počítá v UI na rayonu po každé úpravě.

**Co znamená „jen ke čtení“**

Komponenta `Diff` z kitu ukazuje hotový patch. **Nedá se do ní psát**: nemá kurzor pro úpravy
a neví nic o souboru. To je celé omezení. Všechno ostatní jde.

| Co jde | Jak |
|---|---|
| Vybrat a zkopírovat text, vybrat celé řádky z okraje | vestavěné |
| Přepnout sjednocený pohled a dva sloupce, měnit jejich poměr | vestavěné (`DiffMode`) |
| Vidět změnu po slovech nebo po znacích uvnitř řádku | vestavěné. Dnešní diff to neumí |
| Rozbalit skrytý kontext, sbalit celý soubor | vestavěné |
| Skákat na další a předchozí změnu, na řádek, na soubor | vestavěné |
| Víc souborů v jednom pohledu (celý commit, všechny změny agenta) | vestavěné. Dnešní diff je vždy jeden soubor |
| Kliknout na řádek nebo text a něco udělat | `on_line_click`, `on_text_click`: otevřít soubor v editoru přesně na tom řádku |
| Napsat poznámku k řádku nebo k výběru řádků | tlačítko „+“ a vlastní obsah pod řádkem (`on_add_annotation`, `render_annotation`) |
| Přidat tlačítka do hlavičky souboru | sloty hlavičky |
| Vlastní značky v okraji a zvýraznění rozsahů | `gutter_markers`, `decorations`, `span_highlights` |
| Vyřešit konflikt slučování (moje, jejich, obojí) | vestavěné, vrátí výsledný text |

Co se z toho dá postavit, i když to kit hotové nemá:

- **Přijmout nebo zahodit změnu** po souborech a po hunkách. Tlačítko v hlavičce nebo u hunku
  zavolá git (zahodit) nebo zapíše volbu (zařadit do commitu). Diff se pak vykreslí z nového patche.
- **Komentář pro agenta**: poznámka k řádkům se pošle do chatu i s odkazem na soubor a řádky.
  To dnes Aigent nemá a v prostředí, kde kód píše agent, je to hlavní užití diffu.
- **Živý diff**: když agent nebo uživatel soubor změní, backend pošle nový patch. Komponenta ho
  bere jen celý: vrátí se nahoru, sbalí nezměněné části a barvy počítá znovu. Místo, na které se
  uživatel dívá, proto vrací `diff_view`.

Co se proti dnešku ztratí:

| Ztráta | Náhrada |
|---|---|
| Psaní přímo do strany s pracovní kopií | klik na řádek otevře soubor v editoru na stejném místě |
| Funkce editoru uvnitř diffu (našeptávání, hover, skok na definici, víc kurzorů) | jsou v editoru o klik vedle |
| Hledání uvnitř diffu | **(ověřit)**, jestli ho komponenta má. Jinak vlastní nad `span_highlights` |
| Rozdíl, který se mění při psaní v témže pohledu | značky změn v okraji editoru (stejné hunky) |

**Dopad**

- Vstupem je **jen text patche**. Dva texty komponenta nevezme. Patch tedy vyrobí backend: nový
  požadavek proxy, který vrátí sjednocený patch mezi HEAD a textem bufferu (`git2` to umí).
- Rozbalit jde jen kontext, který patch obsahuje. Řešení: patch s celým souborem jako kontextem,
  komponenta nezměněné části sbalí sama. PoC to tak dělá (`git diff -U1000000`).
- Stejné hunky poslouží pro značky změn v okraji editoru.
- Zed řeší diff jinak: změny ukazuje přímo v editoru a dají se tam upravovat i zařazovat po
  hunkách. To s editorem z kitu nejde, protože neumí vložit obsah mezi řádky (A.2). Kdyby psaní
  v diffu chybělo, cesta je dva editory vedle sebe s výplňovými řádky (`SpacerProvider`),
  se kterou kit počítá.

**Verdikt**

| Část | Verdikt |
|---|---|
| `editor/diff.rs`, `diff_rows.rs`, `diff_lines.rs`, `diff_scroll.rs`, `diff_counts.rs`, `first_line.rs` | **Zahodit** |
| pohled na diff | **Nahradit kitem** |
| `BufferHead` v proxy | **Zůstává**, přibude požadavek na patch |
| diff v chatu (`agent_ui/view/diff.rs`, `changes.rs`) | **Nahradit kitem**, počítání změn v `changes.rs` zůstává |
| přijmout a zahodit hunk, komentář pro agenta | nová práce nad sloty komponenty |
| upravitelný diff vedle sebe | **Odložit** |

### A.7 Hledání

**V souboru:** viz A.2, nahradí ho panel kitu.

**Globální, dnes**

- V proxy: knihovny ripgrepu (`ignore`, `grep-*`), jedno vlákno na požadavek.
- Výsledek přijde **celý najednou na konci**. Žádné průběžné výsledky, žádný limit souborů ani shod.
- Jedna shoda na řádek (první).
- UI pošle požadavek **při každé změně textu, bez prodlevy**.
- Zrušení řeší čítač, který je `static` uvnitř funkce. Sdílí ho všechny proxy v procesu, takže
  hledání v jedné záložce zruší hledání v jiné.
- Nahrazení v souborech není.

**Dopad**

- Backend zůstane, UI se přepíše (v PoC `SearchPanel`: prodleva 200 ms, skupiny po souborech,
  zvýrazněné shody, strop na počet řádků).
- Tři opravy v proxy, které s přechodem nesouvisí, ale bez nich bude nové UI reagovat špatně:
  1. čítač zrušení patří do `Dispatcher`, ne do `static`,
  2. výsledky posílat po dávkách (po souboru nebo po 50 ms) jako oznámení, UI je přidává,
  3. limit shod s příznakem „je toho víc“.
- Výsledky se kreslí virtualizovaně (`List` s `ListDelegate`, hledání vrací `Task`, jehož
  zahození ho zruší).

**Verdikt:** backend **Upravit** (tři opravy), view **Přepsat**.

### A.8 Git

**Dnes**

- `git2` v proxy. Jeden sloučený seznam změn (bez rozdělení na připravené a nepřipravené),
  větve, tagy, počty řádků.
- Commit vybraných souborů (zaškrtávátka), checkout, zahození změn, init, URL souboru na vzdáleném.
- Není: stage a unstage, push, pull, fetch, stash, historie, blame, práce s větvemi.
- Stav se neptá, posílá se sám: po události sledování, uložení, commitu. Jen když se změnil.
- Stropy: přejmenování nejvýš 200×200 párů, počty řádků jen do 2 000 souborů a 4 MiB na soubor.

**Dopad**

- Panel změn se přepíše (v PoC `ChangesPanel`). Commit a zahození jdou přes program `git`, `git2`
  nepouští hooky a nepodepisuje.
- Nový model přidává worktrees: vytvořit, odebrat, vypsat. `git2` to umí, v proxy to není.
- Push a pull chybí i dnes. Když kód píše agent, dělá je agent nebo terminál.

**Verdikt:** backend **Zůstává**, přibude správa worktrees. View **Přepsat**.

### A.9 Terminál

**Zadání** (2.5): pohyb a mazání po slovech a řádcích, rozdělení vodorovně i svisle, víc
záložek s přemisťováním tažením. Nic dalšího není pro první verzi potřeba.

**Dnes**

| Crate | Řádků | Co dělá | Floem |
|---|---:|---|---|
| `pty` | 429 | pseudoterminál a proces přes `alacritty_terminal::tty`, vlastní smyčka nad `polling`, běží v proxy | ne |
| `terminal` | 364 | obrazovka (`alacritty_terminal::Term`) na straně UI, vlákno do ní zapisuje a žádá o překreslení nejvýš jednou za 10 ms | ne |
| `terminal_view` | 2 557 | view, záložky, rozdělení, spouštění a ladění, klávesy | ano |

- Kreslení staví **jeden `TextLayout` na znak při každém překreslení**.
- Chybí: hlášení myši programům (vim, htop), hledání, odkazy mimo `*.rs` a `*.toml`, IME.
- Výstup jde neomezenou frontou, bez zpětného tlaku.

**Jak se splní zadání**

| Požadavek | Čím | Stav |
|---|---|---|
| Skok po slovech (⌥←, ⌥→) a na okraj řádku (⌘←, ⌘→) | klávesa se přeloží na sekvenci, které rozumí shell (`ESC b`, `ESC f`, `Ctrl-A`, `Ctrl-E`) | Aigent to má: tabulky `macos_edit_keys` a `cursor_keys` v `terminal_view/data.rs`, čisté funkce s testy |
| Mazání slova (⌥⌫) a řádku (⌘⌫) | totéž (`ESC DEL`, `Ctrl-U`) | tamtéž |
| Víc záložek | `DockArea` z kitu ve spodním panelu, terminál je jeho panel | hotové v kitu |
| Přemisťování záložek tažením | `DockArea`: změna pořadí i přesun do jiné skupiny | hotové v kitu |
| Rozdělení vodorovně a svisle | `DockArea`: tažení záložky na okraj, nebo `split_at` z příkazu | hotové v kitu, příkazy a klávesy dopsat |
| Uložení a obnova rozložení | `DockArea::dump` a `load` | hotové v kitu |
| Kreslení mřížky | vlastní `Element` | nová práce |

- `DockArea` neumí odmítnout zavření záložky. U editoru to vadí (neuložený soubor), u terminálu
  ne. Proto dock pro terminály ano a pro editor ne (A.13).
- Panel docku dostane `set_active`, když je nebo není vidět. Skrytý terminál o překreslení
  nežádá, jen si poznačí, že má nový obsah.

**Kreslení**

- `pty` a `terminal` zůstanou. Mění se jen příjemce žádosti o překreslení: místo signálu Floemu
  úloha GPUI, která zavolá `cx.notify()` na entitě terminálu.
- Vážné implementace (Zed, bezel) došly ke stejnému tvaru a ten je potřeba napsat vlastní:
  1. v `prepaint` projít mřížku jednou,
  2. pozadí sloučit do obdélníků,
  3. sousední buňky stejného stylu vysázet jako jeden běh (široké a ne-ASCII znaky přišpendlit
     na sloupec, ligatury vypnout),
  4. v `paint` jen přehrát připravené seznamy, pak kurzor.
- Jak to dělá Zed, je popsané ve `var/research/f-terminal-licences.md`. Kód z něj se nebere.
- Sázení řádků jde převzít z `bezel-terminal` (MIT, s uvedením autora), pokud to ušetří čas.
  Z `boltz-terminal` nic.

**Co do první verze nepatří:** hlášení myši programům, hledání v terminálu, odkazy, IME,
terminály pro spouštění a ladění (`RunDebugProcess`). Úlohy z Taskfile stačí pustit jako příkaz
v nové záložce.

**Verdikt**

| Část | Verdikt |
|---|---|
| `pty`, `terminal` | **Zůstává**, zvážit `alacritty_terminal` 0.26 z crates.io místo gitu |
| tabulky kláves v `terminal_view/data.rs` | **Upravit**: vyměnit typ klávesy za `Keystroke` z GPUI |
| `terminal_view/view.rs` | **Přepsat** jako `TerminalElement` (800 až 1 200 řádků **(odhad)**, v prvním rozsahu spíš méně) |
| `terminal_view/panel.rs`, `tab.rs` (záložky, rozdělení) | **Nahradit kitem** (`DockArea`) |
| spouštění a ladění v terminálu | **Odložit** s debuggerem |

### A.10 Debugger

**Dnes:** základní DAP (spuštění, breakpointy, krokování, zásobník, proměnné). Klient v
`plugin_host/dap.rs` (902 řádků, bez Floemu), data `debugger` (611, signály), panel (825).
Chybí attach, vyhodnocení výrazů, konzole. Adaptér existuje jen tehdy, když ho zaregistruje plugin.

**Dopad:** klient zůstane. Panel a data jsou přepis, breakpointy v okraji editoru potřebují
vlastní obsluhu myši (A.2).

**Verdikt:** backend **Zůstává**, UI **Odložit**. V prostředí postaveném kolem agenta má
nejnižší prioritu a nic dalšího na něm nestojí.

### A.11 Proxy a spojení s UI

**Dnes**

- Proxy je vlákno, ne proces. Jeden na záložku okna (otevřenou složku). Vzdálené proxy přes SSH
  jsou odstraněné.
- Žádný asynchronní runtime: vlákna a kanály `crossbeam`.
- UI → proxy: `request_async(požadavek, callback)` a `notification(…)`.
- Proxy → UI, odpověď: callback běží na vlákně proxy. Každé volání ho proto obaluje
  `Scope::create_sender` z Floemu, který hodnotu doručí na vlákno UI. **65 míst ve 21 souborech.**
- Proxy → UI, oznámení: kanál → `ChannelSignal` → jeden efekt s 25 větvemi
  (`handle_core_notification`).
- Výstup terminálu má vlastní kanál a vlákno, aby nezahlcoval ostatní oznámení.
- Produkčním kódem prochází testovací mechanismus `PendingWork`: každý požadavek nese žeton,
  podle kterého testy poznají, že je hotovo.

**Dopad**

- Tohle je šev, na kterém přechod stojí. Na straně proxy se nemění nic. Na straně UI vznikne
  jedna vrstva místo 65 obalů:

```mermaid
flowchart LR
    V[View a entity] -->|požadavek| H[proxy handle]
    H -->|kanál| P[vlákno proxy]
    P -->|callback do oneshot kanálu| T[Task na vlákně UI]
    T -->|update entity, notify| V
    P -->|oznámení do async kanálu| L[jedna úloha na proxy]
    L -->|rozdělí podle druhu| V
```

- `proxy.request(…) -> Task<Result<ProxyResponse>>`. Zahozením `Task` se odpověď přestane čekat,
  což nahrazuje většinu ručních kontrol „je tahle odpověď ještě aktuální“.
- V PoC tomu odpovídá trait `Backend` a `AppState::reload(slot)`. Skutečná implementace
  `Backend` bude volat proxy, sidecar a registr aplikace.
- `Backend` je dnes jen na dotaz. Proxy i sidecar posílají události samy (stav gitu, diagnostika,
  výstup terminálu, zprávy agenta). Trait potřebuje **proud událostí**. To je největší změna
  návrhu PoC, kterou přechod vyžádá.
- `PendingWork` z produkčního kódu zmizí. Testy GPUI mají deterministický plánovač
  (`run_until_parked`). Ten ale nevidí skutečná vlákna proxy, takže testy nad pravým proxy
  potřebují vlastní čekání (`wait_for`) nebo počítadlo rozdělané práce v `proxy handle`.

**Verdikt**

| Část | Verdikt |
|---|---|
| `proxy`, `rpc`, `jsonrpc` | **Zůstává** |
| `workbench/proxy.rs` (297 řádků lepidla) | **Přepsat** jako `proxy handle` nad úlohami GPUI |
| 65 volání `create_sender` | zmizí s kódem, který je obsahuje |
| `handle_core_notification` | **Přepsat**: rozdělení oznámení entitám |
| `PendingWork` | **Zahodit** |

### A.12 Soubory, sledování změn, úložiště

**Dnes**

- Soubory: otevření přes buffer v proxy, hlídané uložení, výpis složky po úrovních, `GetFiles`
  pro celý workspace (bez limitu), vytvoření, přejmenování, duplikace, koš.
- Sledování: `notify`. Otevřené soubory s prodlevou 50 ms (nejdéle 500 ms), workspace po dávkách
  500 ms. Šum z `.git` se filtruje.
- Úložiště `db`: soubory JSON pod `<config>/db/`, zápisy na jednom vlákně. Okna, rozvržení na
  workspace, kurzor a posun na soubor, koncepty zpráv, seznam projektů.
- Průzkumník: líný strom, virtualizace, pojmenování přímo ve stromu, kontextová nabídka, barvy
  podle stavu v gitu, tažení souboru do zprávy agentovi.

**Dopad**

- Backend zůstane. Crate `db` (soubory JSON pod složkou konfigurace) nahradí crate `store` nad
  SQLite (R18). Z `db` se bere jen seznam toho, co se ukládá, a zápis na vlastním vlákně.
- Průzkumník: komponenta `Tree` kitu je virtualizovaná, líná, s více výběry a kontextovou
  nabídkou. Chybí jí přejmenování v řádku, cíle pro tažení a ikony podle typu souboru. Tyto tři
  věci se dopíšou.
- `GetFiles` bez limitu je pro paletu souborů u velkého repozitáře drahý. Paleta souborů má
  hledat na pozadí nad seznamem, který se načte jednou a obnovuje se událostmi sledování.
- Co se ukládá a do které tabulky, je v kapitole 4.4.

**Verdikt:** backend **Zůstává**, `db` **Zahodit** (nahradí `store`), průzkumník **Přepsat** nad `Tree`.

### A.13 Okno: rozvržení, panely, záložky

Rozvržení cíle se po tomto rozboru změnilo: platí kapitola 4.7 (jeden pruh záložek uprostřed,
thread v pravém panelu, thready ve status baru). Část „Dnes“ a verdikty platí dál.

**Dnes**

- Okno → záložky okna (jedna na projekt) → title bar, pracovní plocha, status bar.
- Pracovní plocha: levé panely, sloupec agenta, střed, pravé panely. Spodní panely jen pod středem.
- 13 druhů panelů v 6 pozicích, ikony panelů jdou přetahovat mezi pozicemi.
- Šířky počítá jedna čistá funkce `Columns::fit` (střed nejméně 300, agent 280, strany 150,
  ustupuje nejdřív agent).
- Střed je strom rozdělení (`main_split.rs`, 3 389 řádků) s listy `EditorTabData`. Sedm druhů
  záložek: editor, diff, nastavení, barvy motivu, klávesy, plugin, náhled Markdownu.
- Záložky: tečka u neuloženého, náhledová záložka, tažení mezi skupinami a na okraj.

**Dopad**

- Nový návrh (tento PoC) má jiné rozvržení, protože má jinou prioritu:

```mermaid
flowchart LR
    S[Sidebar: workspace, projekty, sessions, nástroje] --- M[Hlavní část: jedna stránka]
    M --- E[Editor: záložky souborů a diffů]
    M -.pod oběma.- B[Spodní panel: terminály]
```

- Hlavní část ukazuje jednu stránku (přehled, projekt, stránku znalostí, session, workflow,
  problémy) a má historii zpět a vpřed. Editor je panel vpravo, může zabrat celou šířku.
- Strom rozdělení editorů se nepřenáší. Kdyby byl potřeba, kit má `DockArea` (vnořená rozdělení,
  tažení záložek, uložení a obnovení do JSON) a je levnější ho použít než přenášet `main_split`.
- `DockArea` ale neumí odmítnout zavření záložky, takže se nedá zeptat „uložit změny?“. Pro
  editor je proto lepší vlastní `TabBar` (jako v PoC), kde zavření řídí aplikace.
- Sloupec agenta jako zvláštní část okna končí: session je stránka v hlavní části.
- 13 panelů se zmenší na nástroje v sidebaru (Explorer, Search, Changes, Pages, Workflows)
  a spodní panel. Reference, symboly a volání se otevřou jako seznam v editoru nebo v paletě.
- `Columns::fit` je čistá funkce s testy. Pravidla minim se dají převzít, komponenta
  `resizable` kitu má vlastní meze (`size_range`).

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `main_split.rs`, `editor_tab.rs` | 4 070 | **Zahodit** jako kód, pravidla záložek **Přepsat** v malém |
| `panel/view.rs`, `panel/data.rs` (pozice, tažení ikon) | 1 132 | **Zahodit** |
| `panel/columns.rs` | 187 | **Upravit** nebo nahradit mezemi `resizable` |
| záložky okna (`lapce/app.rs`) | – | **Zahodit**, nahrazuje je přepínač workspace |
| `window_tab.rs` | 3 507 | **Přepsat**: rozpadne se do `AppState` a `Workbench` |

### A.14 Title bar, paleta, status bar

**Title bar, dnes:** místo pro semafor, zpět a vpřed, pole palety se jménem workspace, tlačítko
spuštění úlohy, `+N −M` řádků změn, nabídka nastavení, nativní nabídka macOS.

- Kit má `TitleBar` (tažení okna, semafor, celá obrazovka). Nativní nabídka je `cx.set_menus`.
- V PoC hotové: název, zpět a vpřed, pole palety, spuštění úlohy, nabídka aplikace.
- **Verdikt: Přepsat** (505 řádků, malé).

**Paleta, dnes:** 2 071 řádků, 18 druhů, 7 předpon (`:` příkazy, `@` symboly, `/` řádky,
`#` symboly workspace, `>` workspaces, `<` profily terminálu, `?` nápověda). Filtr běží na
vlastním vlákně a starší požadavky zahazuje. Náhled souboru vedle seznamu.

- Kit má `Command`: virtualizované řádky, skupiny, klávesové zkratky u položek.
- Kit **nemá**: fuzzy hledání (jen podřetězec), předpony a režimy, seznam akcí, náhled.
- Fuzzy řazení má Aigent v `text_util/fuzzy.rs` (nucleo), čisté a s testy.
- Pro soubory, symboly a řádky je lepší základ `List` s `ListDelegate` (asynchronní hledání,
  zrušení zahozením úlohy) než `Command`, který filtruje na vlákně UI.
- Past: potvrzení položky posílá akci z prvku s focusem, a tím je v tu chvíli paleta. Akce,
  kterou umí jen editor, by nedorazila. Nejdřív zavřít paletu, vrátit focus, pak akci poslat.
- **Verdikt:** rámec **Nahradit kitem**, druhy a předpony (`palette/kind.rs`, `item.rs`,
  čisté) **Zůstává**, zdroje položek **Přepsat**, fuzzy **Zůstává**.

**Status bar, dnes:** větev, chyby a varování, průběh LSP, přepínače částí okna, řádek a sloupec,
konec řádku, jazyk.

- Kit má `StatusBar` se třemi oblastmi, položky jsou vlastní prvky.
- V PoC hotové: kořen a větev s výběrem worktree, problémy, počet pracujících a čekajících
  agentů, přepínače, pozice, jazyk.
- Chybí průběh dlouhých úloh (indexování serveru). To kit nemá a dopíše se.
- **Verdikt: Přepsat** (544 řádků).

### A.15 Příkazy, klávesy, focus

**Dnes**

- 134 příkazů pracovní plochy (112 s popiskem do palety), 55 vnitřních, 10 okna, 5 aplikace,
  a výčty úprav a pohybů z `floem-editor-core`. Celkem asi 251 jmen.
- Rozeslání: `run_workbench_command` je jeden `match` o 890 řádcích, `run_internal_command` o 450.
- Keymapy v TOML (63 společných, 64 pro macOS), 18 podmínek (`editor_focus`, `list_focus`, …),
  uživatelský soubor, odvázání příkazem s `-`, zápis zpět se zachováním komentářů.
- **Dva systémy focusu**: vlastní `Focus` (7 variant) rozhoduje, kdo dostane klávesy, a focus
  Floemu se ho snaží následovat. 15 implementací `KeyPressFocus`.
- Klávesy jsou uložené jako typy `ui_events` z Floemu.

**Dopad**

- GPUI má akce, kontexty kláves, akordy s časem 1 s, načtení vazeb za běhu a pravidlo, že hlubší
  kontext vyhrává. Nemá čtení souboru keymap.
- Příkaz → akce (`actions!`). Obsluha → `.on_action` na prvku, kterému příkaz patří. Obří `match`
  se rozpadne na obsluhy u jednotlivých částí.
- Podmínka `when` → kontext kláves (`key_context("Editor")`, `"Terminal"`, `"Palette"`).
  Výrazy s `!`, `&&`, `||` GPUI umí.
- Dva systémy focusu se spojí do jednoho (`FocusHandle`). To je zjednodušení, ne ztráta.
- Klávesy jsou v `~/.aigent/keymap.toml` (R17). Formát může zůstat, protože v něm je 127
  výchozích vazeb. Vznikne překladač: jméno příkazu →
  `cx.build_action(jméno)`, zápis klávesy → zápis GPUI, `when` → predikát kontextu, a sledování
  souboru s novým navázáním.
- Editor keymap (693 řádků) se postaví znovu z `Table`, `Kbd` a `cx.intercept_keystrokes`.
- Počet před příkazem a režimy (`Mode`) jsou zbytek po Vimu a nepřenáší se.

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `command` (výčty příkazů) | 992 | **Přepsat** jako akce, seznam a popisky slouží jako zadání |
| `keypress` (model kláves, párování, `KeyPressFocus`) | asi 2 100 bez testů | **Zahodit**, dělá to GPUI |
| `keypress/loader.rs`, výchozí keymapy | – | **Upravit**: formát zůstane, výstupem jsou vazby GPUI |
| `ui/focus_target.rs` | 157 | **Zahodit** |
| editor keymap | 693 | **Odložit** |

### A.16 Nastavení, motivy, ikony

**Dnes**

- `settings` (3 021 řádků, bez signálů): `LapceConfig`, TOML v šesti vrstvách, zápis zpět přes
  `toml_edit`, sledování souboru s prodlevou 500 ms.
- Motivy: 16 základních, 48 syntaktických a 80 barev UI. Tři vestavěné, další ze složky a z pluginů.
- Ikony: 95 konstant, 92 SVG v binárce, motivy ikon, ikony souborů podle jména a přípony.
- Views čtou konfiguraci asi 445× ve stylovacích uzávěrech.

**Dopad**

- `settings` se převezme. Vymění se typy hodnot z Floemu (`peniko::Color`, `FamilyOwned`).
- Kit má vlastní motiv (129 barev) s jiným rozdělením. Motivy Lapce se nepřevádějí (R24):
  aplikace používá formát kitu a výchozí One Dark, jak to má PoC. Views čtou `cx.theme()`.
  Těch 445 čtení konfigurace zmizí s views.
- Šest vrstev nastavení se zmenší na dvě: výchozí hodnoty a `~/.aigent/settings.toml` (R17).
- Živé načtení motivu kit umí (`ThemeRegistry::watch_dir`), živé načtení nastavení zůstane vlastní.
- Okno nastavení: kit má `Settings` (stránky, skupiny, pole, hledání, reset). Model a uložení
  dodá `settings`, popisy polí už jsou v `FIELDS` a `DESCS`.
- Ikony: kit má Lucide (1 830), žádné ikony typů souborů. Vlastní zdroj ikon, který sáhne do
  kitu, když ikonu nemá. Volba ikony podle souboru zůstává.

**Verdikt:** `settings` **Upravit**, motivy Lapce **Zahodit**, okno nastavení **Nahradit kitem**.

### A.17 Agent panel

**Dnes**

- `agent_ui`, 13 979 řádků. Model (`AgentPanelData`, `ThreadData`) je oddělený od views a jde
  testovat bez okna. Posílá jen `panel`.
- Stav je skoro celý v signálech: `ThreadData` má 21 polí `RwSignal`, model používá 25 efektů.
- Pojmy: v tomto rozboru je „session“ a „vlákno“ totéž co thread z kapitoly 2.10. Sidecar
  a SDK mu říkají `session`.
- Čte události ve tvaru ACP (`SessionUpdate`, `ToolCall`, `ContentBlock`), které mu bridge
  připravuje ze zpráv SDK.
- Funkce: víc vláken naráz, fronta zpráv, povolení, otázky, výběr režimu, modelu a úsilí, účty,
  zmínky `@soubor`, lomítkové příkazy, obrázky, úprava starší zprávy, sbalování hotových kroků,
  výstup příkazů, diffy v chatu, lišta kontextu, kvóta, plán, úlohy na pozadí, vnoření subagenti,
  koncepty, nepřečtené.
- Vstup zprávy v aplikaci je editor Lapce, ne součást `agent_ui`.

**Dopad**

- Mění se obě strany panelu naráz: UI (Floem → GPUI) i zdroj dat (bridge → `claude-agent`, 2.6).
  `agent_ui` proto není kód k přenesení, ale **seznam chování**, které má nový chat umět.
- Sidecar posílá zprávy SDK beze změny. Převod „zpráva SDK → položka přepisu“ (text, krok,
  nástroj, subagent, plán) dnes dělá bridge v TypeScriptu. Nově ho dělá Rust.
- Co panel dnes dostává od bridge a jak to dá crate `claude-agent`:

| Funkce panelu | `claude-agent` |
|---|---|
| nový thread, pokračování uloženého | `Claude::open(Options)`, volba `resume` |
| zpráva, další zpráva během tahu | `Session::send`, `send_with` s prioritou. Fronta s úpravou a přeřazením zůstává v aplikaci |
| zastavení tahu, jedné úlohy | `interrupt`, `stop_task` |
| model, effort, režim povolení | `set_model`, `apply_settings` (hodnoty podle Claude Code), `set_permission_mode` |
| povolení a otázky | událost `Event::Permission`: `allow`, `allow_with`, `allow_always`, `deny`. Zahozené povolení znamená ne |
| vrácení souborů ke starší zprávě | `rewind_files` |
| zaplnění kontextu | `context_usage` |
| seznam threadů, historie, subagenti | `conversations().list`, `messages`, `subagents`, `subagent_messages` |
| přejmenování, archivace a obnovení, větvení, smazání | `conversations().rename`, `archive`, `unarchive`, `fork`, `delete` |
| příkazy, modely, účet | `About` z `open` |
| nástroje aplikace pro Clauda | `Tool::new`, předané v `Options` |
| víc účtů | další `Claude` s vlastním `CLAUDE_CONFIG_DIR` |
| nepřečtené, přiřazení k projektu, koncepty | aplikace, tabulka `thread_meta` |
| kvóta | **(ověřit)**, jestli ji SDK nabízí |

- PoC má `thread_view` navržený nad stejným chováním (zprávy, kroky, povolení, fronta, volby).
- Aby stream odpovědi nepřekresloval celý přepis každých 30 ms, má být **každá položka přepisu
  vlastní entita** a seznam virtualizovaný.
- Vstup zprávy bude `Textarea` nebo editor z kitu, našeptávání zmínek a příkazů přes jeho
  `CompletionProvider`.
- Testy modelu (67 testů) jsou scénáře, které má nový model splnit. Zápis se změní.

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| logika bez typů ACP (`changes`, `mention`, `message`, `view/rows`) | asi 1 300 | **Upravit** |
| model (`thread`, `panel`, `turns`, `compose`, `setup`, `question`, `transcript`, `tool`) | asi 5 900 | **Přepsat** jako entity nad zprávami SDK |
| views | 5 885 | **Přepsat**, podle `session_view` z PoC |
| `acp_backend.rs` | 484 | **Zahodit** |

### A.18 Bridge, ACP a `claude-agent`

**Dnes**

- Bridge: proces v Bunu z projektu `builders` (`packages/bridge`). Dělá tři věci: Claude Agent
  SDK, stránky MDX, workflows Builders.
- Crate `bridge` (3 799 řádků): protokol verze 1, 31 požadavků, 2 dotazy od bridge, 7 oznámení.
- `acp` (5 073) a `agent` (910): klient Agent Client Protocol a záložní cesta bez bridge.
- `jsonrpc` (1 922): proces, roury a ukončení pro `acp` a `bridge`. Nic jiného ho nepoužívá.
- V proxy `bridge.rs` a `agent.rs` (433 řádků), v `rpc` oznámení agenta a bridge, v `settings`
  sekce `[agent]` a `[bridge]`.
- Větev `remove-acp` mazala jen ACP. S novým zadáním ji nemělo smysl slučovat.

**Dopad** (2.6)

- Všechno výše zmizí. Tři práce bridge se rozdělí:

| Práce bridge | Kam jde |
|---|---|
| Claude Agent SDK | crate `claude-agent` ve složce `sidecar/`: asi 2 500 řádků Rustu a 560 řádků TypeScriptu |
| stránky MDX | Rust (A.20) |
| workflows | Rust (A.19) |

- Crate je hotový a přesune se do `aigent/sidecar` (2.6). Program v TypeScriptu má přeložený
  uvnitř, aplikace o něm neví a nepotřebuje Bun ani Node.js. Async runtime nepotřebuje.
- Má typy zpráv (`Message`), testy s náhradou Clauda, testy se skutečným Claude Code a vzorky
  skutečných zpráv. Běží jen na macOS s Apple Silicon.
- Události už nepůjdou přes proxy: crate → úloha GPUI → entity.
- Jeden `Claude` na účet pro celou aplikaci (R11), spuštěný až prvním použitím.
- Chování, které stojí za přenesení z dnešního klienta bridge: start prvním požadavkem, nový
  start po pádu, požadavky čekají během `initialize`, kontrola verze protokolu, ukončení skupiny
  procesů po 2 s.
- Riziko: aplikace závisí na verzi SDK a na tom, co crate z SDK pustí dál (`sidecar/src/claude.ts`).
  Postup aktualizace SDK je v jeho README.

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `bridge`, `acp`, `agent`, `jsonrpc` | 11 704 | **Zahodit** |
| `proxy/bridge.rs`, `proxy/agent.rs`, části `rpc` a `settings` | asi 700 | **Zahodit** |
| crate `claude-agent` | asi 2 500 | hotový, přesunout do `sidecar/` (fáze 0) |

### A.19 Workflows

**Dnes**

- `workflow_ui` (4 271 řádků) je panel nad workflows projektu Builders: úlohy z tabule, běhy
  s kroky, historie, koncepty komentářů pro GitLab.
- Krok v protokolu má jen jméno, stav, časy, cenu a chybu. Žádný graf, žádný detail agenta.
- Workflows samotné jsou v TypeScriptu v Builders.

**Cíl** (2.7, 4.6)

- Workflows běží v Rustu a skládají se v aplikaci z bricks. Panel Builders se nepřenáší.
- Pojmy (brick, krok, workflow, spojení, běh) a obrázek jsou v kapitole 4.6, práce ve fázi 10.

**Dopad**

- Brick agent má oporu už dnes: `Claude::run::<T>(prompt, Options)` pustí jeden dotaz a odpověď načte do
  typu, ze kterého vzniklo schéma (`schemars`). Workflow skládané za běhu typ v Rustu nemá,
  takže klient potřebuje variantu se schématem jako daty (pokus P5).
- Schémata jsou soubory JSON Schema v `~/.aigent/schema` (R20). Stejné schéma slouží jako
  výstup agenta, pro kontrolu spojení kroků a jako tvar uložených záznamů.
- Vlastní typy, které uživatel zmínil (neprázdný text, kladné číslo), se zapíšou klíčovými slovy
  JSON Schema (`minLength`, `pattern`, `exclusiveMinimum`) a sdílí se přes `$ref`.
- Kontext z Pages „podle identifikátoru“: stránka je jméno šablony, sekce má `id` v komponentě
  `Section`. Do promptu jde její podoba v Markdownu.
- Brick fetch se při tvorbě kroku pouští naostro, aby šlo vybrat části odpovědi. Editor kroku
  tedy umí krok spustit samostatně a ukázat výstup.
- Observatory z PoC (graf, volání, tokeny, nástroje) dostane data přímo z enginu: engine vidí
  každou zprávu SDK každého kroku a ukládá ji do `runs/<běh>/<krok>.jsonl`.
- Engine běží v procesu aplikace (R22).

**Verdikt**

| Část | Verdikt |
|---|---|
| `workflow_ui` | **Zahodit**; `format.rs` (časy, ceny) **Zůstává** |
| engine, bricks, schémata, tabulky workflows a běhů | nová práce v Rustu (fáze 10) |
| editor workflow, Observatory | nová práce v UI, podle `workflow_view` z PoC |

### A.20 Pages (znalosti)

**Dnes**

- Bridge spustí `assets/docs/{route}.mdx` jako JavaScript a vrátí stránku jako **bloky**:
  markdown, tabulka, seznam, strom, detail, graf, akce.
- `pages/blocks.rs` je převede na `markdown::Document`, ten vykreslí `markdown_view`.
- Živé změny přes oznámení, překreslí se jen bloky, které se liší.
- Dvě publika: lidé a agenti. Akce na stránce smí volat jen vybrané metody.
- Jedna sada stránek na workspace. Žádné rozdělení na workspace a projekt.

**Cíl** (2.8, 4.5)

- Stránky jsou šablony MDX v `~/.aigent/pages`, stejné pro všechny workspaces a projekty.
- Data jsou v SQLite a komponenta je bere dotazem SQL v atributu (R19).
- Markdown se negeneruje. Agent čte stránky nástroji aplikace.
- Zápis šablony a pravidla jsou v kapitole 4.5, práce ve fázi 5.

**Dopad**

- Parser je po ruce: crate `markdown` 1.0, který kit používá, umí konstrukce MDX (prvky JSX
  s atributy) a vrací je jako uzly stromu. `TextView` má MDX jako volitelné rozšíření
  *(ověřeno pokusem P4, platí druhá cesta)*: buď pustí vlastní komponenty přes pluginy, nebo se strom projde
  vlastním kódem a `TextView` kreslí jen text mezi komponentami.
- Sada komponent má výchozí bod v dnešních druzích bloků. Na začátek stačí sekce, tabulka,
  seznam, hodnota a detail. Tabulka přes `Table` kitu.
- Každá komponenta má dvě podoby: view a Markdown. Podoba v Markdownu nahrazuje dnešní publikum
  „agenti“ i příkaz `docs/build`.
- Živé změny: sledování `~/.aigent/pages` a `~/.aigent/schema` (`notify` už v projektu je)
  a událost ze `store` při zápisu záznamu.
- Co se z dnešního řešení nepřenáší: vyhodnocení MDX jako JavaScriptu, bloky posílané bridgem,
  generované soubory `.md`, akce na stránce.

**Proč SQL a ne výrazy z původní představy**

| Možnost | Proč ne |
|---|---|
| Zápis ve stylu Diesel | DSL překládá kompilátor Rustu, za běhu ho pustit nejde |
| Vlastní jazyk výrazů | nejvíc práce a neumí nic, co by neuměl SQL |
| Deklarativní atributy (`sort`, `filter`) | každá nová potřeba je nový atribut v Rustu |

SQL nepotřebuje žádný vlastní parser, uživatel i agent ho znají a spojení jen pro čtení
s časovým limitem ho drží v bezpečných mezích.

**Verdikt**

| Část | Verdikt |
|---|---|
| `pages/blocks.rs` (bloky z bridge) | **Zahodit**, druhy bloků slouží jako seznam komponent |
| `pages/link.rs`, `tree.rs`, `icon.rs` | **Zůstává** |
| `page_view`, `pages_view`, `preview_bar` | **Přepsat** |
| šablony, komponenty, dotazy, záznamy, nástroje pro agenta | nová práce v Rustu (fáze 5) |

### A.21 Projects

**Dnes**

- Projekt **je složka**. Nemá id, jméno ani popis.
- „Běží“ = má záložku okna, a tím proxy, bridge, terminály a agenty. Po startu běží jen ten,
  který byl vidět.
- Vlákna všech projektů vypíše jeden bridge, postupně, jednou. Pak už jen oznámení o stavu.
- Stav projektu je nejvyšší stav jeho vláken (klid < nepřečteno < pracuje < čeká < selhal).

**Dopad**

- Slovník se posouvá. Dnešní „projekt“ Aigentu je v novém modelu **Workspace** (nebo kořen
  worktree). Nový **Project** je dlouhodobý kontext práce a v Aigentu nemá protějšek.
- Workspaces, projekty, worktrees a údaje o sessions jsou v SQLite (4.4). Workspaces se přidávají
  v aplikaci, žádné procházení složek.
- Seznam vláken dá `sdk/call listSessions`. Stav vlákna (pracuje, čeká, selhal) si aplikace
  odvodí sama ze zpráv otevřených sessions, bridge ho už neposílá.
- Pravidla, která stojí za přenesení: jen zobrazený workspace spotřebovává prostředky, vlákna se
  neptají opakovaně, stav se skládá z vláken.

**Verdikt:** `projects/rows.rs` **Upravit**, zbytek **Přepsat** podle sidebaru PoC.

### A.22 Markdown, Mermaid, matematika

**Dnes**

- `markdown` (6 621 řádků): vlastní parser nad `pulldown-cmark`, podmnožina HTML, automatické
  odkazy, front matter, upozornění ve stylu GitHubu.
- `markdown_view` (9 901 řádků): view nad Floemem. Bez virtualizace podle viditelné části, bloky
  se ale drží podle otisku obsahu. Výběr textu jen uvnitř jednoho odstavce.
- `mermaid` (1 816): vykreslí diagram do SVG bez prvků `<text>`. `math` (184): vzorec do SVG.
- Streamovaná odpověď přeparsuje **celou zprávu** každých 30 ms.

**Dopad**

- `TextView` kitu: nadpisy, seznamy, úkoly, tabulky, obrázky, poznámky pod čarou, HTML, kód se
  zvýrazněním, výběr přes bloky, kopírování jako zdroj.
- Streamování: `push_str` přeparsuje jen poslední blok, na pozadí. To je lepší než dnes.
- Mermaid kit nemá, matematiku jen rozpozná a nevykreslí. Obojí se doplní pluginem
  (`MarkdownPlugin`), který zavolá `mermaid::render` nebo `math::render` a výsledné SVG vloží
  jako obrázek. Oba crates jsou bez Floemu.
- Shoda syntaxe s dnešním parserem (*ověřeno, co chybí, je v `docs/decisions.md`*): upozornění `> [!NOTE]` (kit má `block_surface`),
  `details`, atributy nadpisů, popis kódu `lang [soubor] {řádky}`, zarovnání.
- Odkazy ve zprávách (soubor s řádkem, web, stránka) řeší `pages/link.rs`, ten zůstává.

**Verdikt**

| Část | Řádků | Verdikt |
|---|---:|---|
| `markdown` | 6 621 | **Nahradit kitem**, po ověření shody syntaxe |
| `markdown_view` | 9 901 | **Nahradit kitem**, čisté části (`chart_scale`, `layout`) **Zůstává** pro bloky stránek |
| `mermaid`, `math` | 2 000 | **Zůstává**, přibude plugin |

### A.23 Start aplikace a okna

**Dnes:** argumenty, složka profilu, první kopie nastavení z Lapce (ta odpadá, 2.1), načtení prostředí shellu,
odpojení od terminálu, jediná instance přes lokální socket, databáze, sledování nastavení,
stažení gramatik. Okna se obnoví z úložiště, v každém jen záložka, která byla vidět.

**Dopad:** vše před otevřením okna je bez Floemu (`crash`, `errors`, `logging`, `grammars`,
`paths`, socket) a zůstane. Otevření okna a obnova rozvržení se přepíše nad `cx.open_window`.
Ukládání polohy okna kit nemá, GPUI dá jen `window_bounds()`.

**Verdikt:** start **Upravit**, okna **Přepsat** (`lapce/app.rs` 4 656 řádků, z toho 3 213 view).

### A.24 Testy a nástroje

**Dnes**

- 847 UI testů na vlastním běhovém prostředí: každý test ve vlastním procesu, bezhlavá aplikace
  Floemu, ovládání přes `floem_mcp`.
- Prvky se hledají podle role a jména ve stromu AccessKit. Testovací id nejsou.
- 693 testů smí číst stav aplikace přímo (asi 770 čtení signálů).
- 12 obrázků z CPU rendereru porovnaných bajt po bajtu.
- Testuje se i klid: po ustálení nesmí proběhnout žádný efekt, styl ani rozvržení.
- Jednotkové testy mimo UI: 196 v backendu, 96 kolem textu a editoru (12 potřebuje Floem),
  přes 200 kolem agenta, bridge a Markdownu.
- `xtask`: čtyři pravidla. Jen `button-tooltip` čte tvary kódu Floemu.

**Dopad**

- Jednotkové testy crates bez Floemu běží dál beze změny. To je záchranná síť pro backend.
- UI testy s Floemem spustit nejde. Nejsou ale ztracené: jsou to scénáře chování.
- Co test potřebuje od frameworku (14 schopností) a co dává kit:

| Schopnost | Kit |
|---|---|
| bezhlavá aplikace ze skutečného startu | ano (`TestAppContext`, `HeadlessAppContext`) |
| strom okna s rolí, jménem, stavem, hranicemi | ano, prvek ale musí volat `.test_support()` |
| klik, focus, posun | ano, skutečné trefování |
| ukazatel na souřadnicích, tažení, kolečko | ano |
| klávesy s modifikátory | ano; fyzický kód klávesy s rozložením **(ověřit)** |
| text přes IME | ano (`TestInput`) |
| změna velikosti okna | ano, simulovaná |
| čekání na ustálení | `run_until_parked` pro úlohy GPUI, **ne** pro vlákna proxy |
| obrázek okna | ano, se skutečným sázením textu |
| schránka | ano, simulovaná |
| počítadla efektů a rozvržení | **ne**, klid se musí měřit jinak (počet vykreslení) |
| chyby frameworku jako selhání testu | zčásti (paniky), vlastní vrstva nad logem zůstává |
| čtení stavu aplikace | ano (`cx.read`) |
| stejné ovládání proti skutečné binárce | ano (feature `driver`, stdin nebo socket) |

- Ovladač testů (`driver.rs`, 1 641 řádků) se napíše znovu nad těmito nástroji. Těla testů,
  která jdou přes UI, se změní málo (`has_node`, `click_node`, klávesy). Těla, která čtou
  signály, se přepíšou.
- Testy poběží v jednom procesu s deterministickým plánovačem a falešným časem. Budou řádově
  rychlejší než dnešní proces na test.
- Testy editoru (diff 98, první řádek 25, zalamování 11 a další) testují kód, který mizí.
  Nepřenáší se, odpovídá za ně kit.
- PoC má stejný vzor už dnes: `workbench/tests/ui.rs` otevře celé okno nad mockem, kliká a píše.

**Verdikt**

| Část | Verdikt |
|---|---|
| jednotkové testy crates bez Floemu | **Zůstává** |
| UI testy (32 988 řádků) | **Přepsat** po oblastech, současně s oblastí |
| ovladač testů | **Přepsat** nad `gpui_kit::test` |
| obrázky | **Přepsat** nad `HeadlessAppContext` |
| `xtask button-tooltip` | **Přepsat** na tvary stavitelů kitu |
| ostatní pravidla `xtask`, test vrstev | **Zůstává** |
| Taskfily | **Upravit** (`test.yml`, knihovny pro Linux v `repo.yml`) |

## Příloha B: reagovat hned, v klidu nic nedělat

Aigent má na tohle řadu mechanismů. Některé zůstanou v backendu, některé GPUI dělá samo
a některé je potřeba napsat znovu. Seřazeno podle toho, co se s nimi stane.

**Zůstává v backendu beze změny**

| Mechanismus | Kde |
|---|---|
| Jazykový server a plugin se spustí až s prvním souborem jazyka | `plugin_host/catalog.rs` |
| Sledování souborů: 50 ms klidu na soubor, dávky 500 ms pro workspace | `proxy/quiet_paths.rs`, `dispatch.rs` |
| Stav gitu se posílá jen při změně, se stropy na počty | `proxy/dispatch.rs` |
| Výstup terminálu žádá o překreslení nejvýš jednou za 10 ms | `terminal/event.rs` |
| Uložení se odmítne, když se disk změnil | `buffer`, `proxy` |
| Zápisy úložiště na jednom vlákně | `db` |
| Síť: 10 s limit, opakování, přepínač offline | `http_client` |
| Diagramy: nejvýš 4 vlákna, limit 10 s, cache 128 kusů | `mermaid` |

**Dělá GPUI nebo kit sám**

| Dnes v Aigentu | V GPUI |
|---|---|
| Virtuální seznamy (14×) | `uniform_list`, `v_virtual_list`, `List`, `Tree`, `DataTable` |
| `keyed_stack`: přestaví se jen změněné řádky (32×) | jiný model: překreslí se view entity, která zavolala `notify`. Malé entity = malé překreslení |
| `dispose_after_update`, `Scope` na jednotku (12×) | životnost entity, zahození `Subscription` |
| Zahazování staré odpovědi podle čísla požadavku | zahození `Task` úlohu zruší |
| Blikání kurzoru jen s focusem | kit |
| Editor sází jen viditelné řádky | kit, navíc dlouhé řádky po oknech |
| Parsování syntaxe mimo vlákno UI | kit, navíc rozpočet 2 ms na úpravu |
| Okno v pozadí | GPUI omezí na 30 snímků za sekundu, stejně v úsporném režimu |
| Snímek jen při změně | GPUI kreslí jen „špinavé“ okno |

**Napsat znovu, jinak se chování ztratí**

| Mechanismus | Jak v GPUI |
|---|---|
| Po startu běží jen zobrazený projekt | proxy vzniká prvním použitím kořene, sidecar prvním použitím agenta (R11) |
| Proces se SDK se spustí prvním použitím, po pádu dalším | ověřit, co z toho crate `claude-agent` dělá sám, zbytek doplnit v `backend` |
| Agent se spustí až kliknutím do zprávy, uložené vlákno se čte bez spuštění Claude | historii číst přes `getSessionMessages`, session otevřít až s první zprávou |
| Panely se načítají až při prvním zobrazení | `AppState::reload(slot)` jen pro to, co je vidět. PoC to tak má |
| Vlákna se vypíšou jednou, pak jen události | proud událostí v `Backend` (A.11) |
| Stream odpovědi: jeden zápis za 30 ms | sbírat kousky a volat `notify` jednou za 30 ms, položka přepisu jako vlastní entita |
| Přepis chatu virtualizovaný, výška řádku odhad a pak měření, kotva při posunu | `gpui::list` s proměnnou výškou |
| Spinner jen když je vidět a okno je vpředu | prvek s animací nevykreslovat mimo obraz. `request_animation_frame` drží okno v kreslení, dokud se volá. Ctít `reduce_motion` |
| Hodiny workflows tikají jen s běžícím během a zobrazeným panelem | časovač jako `Task` držený view, zahodí se s ním |
| Kvóta se ptá nejvýš jednou za 60 s a jen s běžícím agentem | pravidlo v modelu |
| Koncepty zpráv se ukládají 500 ms po psaní | časovač, nová úprava ho nahradí |
| Nastavení se načte jednou po dávce změn (500 ms) | zůstává v `settings/watcher.rs` |
| Hover až po prodlevě | kit (150 ms) |
| Limity výpisů (500 řádků výstupu, 200 řádků diffu, 50 návrhů, …) | konstanty přenést s logikou |
| Test klidu: po ustálení žádná práce | nový test: po `run_until_parked` a posunu času se okno nevykreslí |

**Co dnes chybí a při přepisu se má doplnit**

| Chybí | Důsledek dnes | Řešení |
|---|---|---|
| Prodleva globálního hledání při psaní | hledání na každý znak | 200 ms v UI (PoC to má) |
| Průběžné výsledky a limit hledání | u velkého repozitáře nic a pak všechno | dávky a strop (A.7) |
| Čítač zrušení hledání je sdílený | hledání v jedné složce ruší jiné | přesunout do `Dispatcher` |
| Prodleva požadavků LSP po úpravě | čtyři požadavky na každý znak | kit čeká 100 ms, adaptér ruší starší |
| Zpětný tlak výstupu terminálu | `yes` zaplní paměť | omezená fronta, čtení čeká |
| Barvení závorek na vlákně UI nad celým textem | zadrhnutí u velkých souborů | funkce mizí |
| Každá úprava zahodí všechna rozvržení řádků | zbytečné sázení | kit to nedělá |
| Jeden `TextLayout` na znak terminálu | drahé kreslení | běhy stejného stylu (A.9) |
| Řádné ukončení jazykových serverů | servery nedostanou `shutdown` | doplnit do `lsp.rs` |
| Limit `GetFiles` | celý strom v jedné odpovědi | seznam držet a obnovovat událostmi |

## Příloha C: výchozí stav, kit a licence

### Aigent

- 38 crates, asi 148 tisíc řádků kódu a 40 tisíc řádků testů. Fork Lapce, Apache-2.0.
- Vrstvy podle `docs/crates.md`: 0 backend, 1 základ, 2 základ UI, 3 doména, 4 shell (`workbench`),
  5 aplikace (`lapce`). Test hlídá, že nižší vrstva nezávisí na vyšší.
- Floem je `lapce/floem` na revizi `ce18988`, ne vlastní fork.

Jak je kód svázaný s Floemem:

| Oblast | Řádků | Bez Floemu | Logika nad signály | View a události |
|---|---:|---:|---:|---:|
| Text a editor (`buffer`, `language`, `editor`, `find`, `completion`, `encoding`, `text_util`) | 20 709 | 43 % | 35 % | 22 % |
| Backend (`proxy`, `rpc`, `plugin_host`, `jsonrpc`, `pty`, `terminal`, `terminal_view`, `debugger`, `db`, `paths`, …) | 27 339 | 88 % ¹ | 9 % | 3 % |
| Shell (`workbench`, `lapce`, `command`, `keypress`, `settings`, `common`, `app_types`, `ui`, `tip`) | 51 507 | 25 % | 42 % | 33 % |
| Agent (`agent_ui`) | 13 979 | 15 % | 41 % | 44 % |
| Workflows (`workflow_ui`) | 4 271 | 7 % | 39 % ² | 54 % |
| Markdown (`markdown`, `markdown_view`, `mermaid`, `math`) | 15 257 ³ | 66 % | 4 % | 30 % |

¹ Z toho asi 12 400 řádků používá jen datové typy `floem_rope` a `floem-editor-core` (rope a rozdíl
dvou textů). Tyto dva crates nemají s UI nic společného, viz A.1.
² Včetně testů modelu. ³ Bez testů `markdown_view`.

„Logika nad signály“ je prostřední sloupec, na kterém záleží nejvíc. Je to chování (co udělá
příkaz, jak se řadí fronta zpráv, kdy se pošle požadavek na server), jenže každé čtení a zápis
stavu je volání signálu Floemu. V TypeScriptu by to byl kód, kde je každá proměnná `signal()`
ze SolidJS a logika žije v `createEffect`. Takový kód nejde převzít výměnou importu. Dá se z něj
ale opsat chování.

### gpui-kit 1.2.0

- Tři crates: `gpui-base` (jádro bez vzhledu, včetně editoru a docku), `gpui-component` (vzhled,
  popovery, panely), `gpui-kit` (fasáda a testovací nástroje).
- PoC překládá **oficiální `gpui` 0.3.0** od Zedu (Apache-2.0), ne `gpui-fast` od Longbridge.
  Přepnutí je jeden feature flag kitu. Proto se GPUI importuje jen přes `gpui_kit::*`.
- Cizí crates nad GPUI (terminály, palety) jsou svázané s jinými verzemi GPUI (0.2.2, `gpui-pre`
  0.3.10, `bezel-gpui` 0.4.5). Jejich view do okna kitu vložit nejde. Dá se z nich jen převzít
  zdrojový kód, pokud to dovolí licence.

Co kit má a nemá, je u jednotlivých částí v příloze A.

### Licence

| Zdroj | Licence | Jak s tím |
|---|---|---|
| Aigent, Lapce, `floem_rope` | Apache-2.0 | převzít |
| `floem-editor-core`, Floem | MIT | převzít |
| `gpui` 0.3.0, `gpui-kit`, `gpui-base`, `gpui-component` | Apache-2.0 | použít, jde i fork |
| `language/src/syntax/mod.rs` (podle Helixu) | MPL-2.0 | převzít jde, soubor zůstává pod MPL |
| Zed: `gpui`, `sum_tree`, `http_client`, `collections`, `util` | Apache-2.0 | převzít |
| Zed: `editor`, `text`, `rope`, `language`, `lsp`, `project`, `worktree`, `terminal`, `search`, `git`, `buffer_diff`, `picker`, `fuzzy`, `command_palette`, `workspace` a dalších 15 | GPL-3.0 | **kód ne, rozhodnutí ano** |
| `bezel-terminal` 0.3.3, `ely-terminal` 0.1.1 | MIT | zdrojový kód ano, s uvedením autora |
| `gpui-terminal` 0.1.0 | MIT nebo Apache-2.0 | zdrojový kód ano |
| `boltz-terminal` 0.3.3 | uvádí Apache-2.0 | **ne**: 1 031 z 1 742 výrazných řádků je shodných s GPL kódem Zedu |
| `gpui-keybinding` 0.6.0 | GPL-3.0 | **ne** |

Jde o čtení polí `license`, ne o právní posudek.

**Jak čerpat ze Zedu** (2.4)

1. Před návrhem části najít v Zedu, kde ji řeší, a přečíst to.
2. Vlastními slovy zapsat, **co** rozhodli a **proč** (jaký problém tím obešli).
3. Implementovat z toho zápisu nad vlastními typy, ne s otevřeným souborem Zedu vedle.
4. Nepřebírat kód, komentáře ani rozsáhlou stavbu souboru. Pojmy oboru (anchor, snapshot,
   transakce) jsou v pořádku.

## Příloha D: rizika a co není ověřeno

**Když pokus nevyjde**

| Pokus | Záložní cesta |
|---|---|
| P1 editor + proxy + LSP | je to jádro R3 a R4. Nejdřív změnit zprávu `Update` v proxy z `RopeDelta` na rozsah a text. Když ani to nedrží, držet text jen v editoru a proxy posílat při uložení a pro server celý text |
| P2 `claude-agent` v GPUI | úprava crate nebo protokolu v `sidecar/` |
| P3 gramatiky | vlastní `InputHighlighter` nad `language/src/syntax` (kit to dovoluje bez forku), nebo jen 35 jazyků přeložených v kitu |
| P4 MDX | projít strom vlastním kódem a `TextView` použít jen na text mezi komponentami |
| P5 schémata jako data | kontrolu spojení zúžit na shodu jména schématu a výstup agenta ověřit proti schématu až po odpovědi |
| P6 terminál | převzít sázení řádků z `bezel-terminal` (MIT, s uvedením autora) |
| P7 chat nad `TextView` | vlastní view nad parserem kitu |
| P8 velké soubory | nad zjištěnou mezí otevřít jen ke čtení bez zvýraznění |
| P9 test nad proxy | testy okna jen nad `mock_backend`, proxy testovat zvlášť |

**Rizika**

| Riziko | Dopad | Kde se řeší |
|---|---|---|
| Kopie textu v proxy se rozejde s editorem | server vidí jiný text, uložení zapíše špatný obsah | P1, kontrola revizí (A.2) |
| Rozdíl `lsp-types` 0.95 a 0.97 | převod na každé odpovědi, nebo zvednutí verze přes `psp-types` | fáze 9 |
| Editor kitu nestačí na velké soubory (dokumentace říká „asi 50 tisíc řádků“) | horší než dnes u velkých souborů | P8 |
| Stažené gramatiky nejdou načíst nebo dotazy nesednou | 93 jazyků bez barev | P3 |
| Zprávy SDK nestačí na vše, co chat ukazuje, nebo se mění s verzí SDK | převod v Rustu se rozbije s aktualizací | P2, připnout verzi SDK, testy na nahraných zprávách |
| TypeScript v `claude-agent` je dočasný (čeká se na SDK pro Rust) | vnitřek crate se bude měnit | veřejné API crate má zůstat stejné, aplikace ho volá jen z `backend` |
| Dotaz ze šablony je pomalý nebo zamkne databázi | stránka se nevykreslí, zápis čeká | spojení jen pro čtení, časový limit, režim WAL |
| Schémata bricks jako data | kontrola spojení jen částečná, chyby až za běhu | P5 |
| Běh workflow v procesu aplikace | zavření okna běh ukončí | R22, po startu se označí jako přerušený |
| `TextView` neumí část syntaxe, kterou chat a stránky používají | zobrazí se jinak | P4 a P7 |
| `Diff` kitu s patchem přes celý velký soubor | pomalé otevření | fáze 4, změřit na souboru s 10 tisíci řádky |
| Kit je mladý a mění se (1.2.0), `gpui` 0.3.0 je připnuté přesnou verzí | aktualizace může rozbít API | připnout verze, aktualizovat vědomě |
| Chybí code lens a přilepené hlavičky | ztráta funkce proti dnešku | přijato (kapitola 8) |
| Jeden soubor nejde mít ve dvou editorech | žádné rozdělení stejného souboru | pravidlo jedné záložky |
| Více worktrees = více jazykových serverů | paměť | pravidlo startu a konce serveru (fáze 9) |
| Testy nad pravým proxy nejsou deterministické | pomalé nebo vratké testy | P9 |
| Registr pluginů a `psp-types` patří Lapce | cizí závislost pro LSP | později přímé spuštění serveru z nastavení |
| Dokud nevznikne okno, není co spustit | dlouho žádná zpětná vazba | fáze 0 a 1 držet krátké, backend ověřovat testy |

**Neověřeno vůbec**

- Nic nebylo přeloženo dohromady. Že `floem_rope` a `floem-editor-core` jdou použít bez Floemu,
  stojí na jejich manifestech a hledání v kódu. Ověří to fáze 0.
- Z `claude-agent` je přečtené README a seznam veřejných funkcí crate, ne těla funkcí.
- Ze Zedu jsou přečtená jen místa uvedená v první tabulce v A.2.
- Chování `gpui-fast` a jeho shoda s `gpui` 0.3.0.
- Podíly kódu ve smíšených souborech jsou odhad.
- Která vlákna volají callbacky proxy a jestli proxy požadavky slučuje.
- Licence jsou čtené z polí `license`.

## Příloha E: crates Aigentu a verdikt

| Crate | Řádků | Vrstva | Verdikt |
|---|---:|---|---|
| `workbench` | 32 071 | shell | **Přepsat**; čisté části (2 571) zůstávají, `main_split` a panely zahodit |
| `editor` | 14 489 | doména | **Nahradit kitem** a **Přepsat** jako model dokumentu; diff zahodit |
| `agent_ui` | 14 151 | doména | **Přepsat** nad zprávami SDK; logika bez ACP (asi 1 300) upravit |
| `markdown_view` | 9 901 | doména | **Nahradit kitem** |
| `plugin_host` | 8 614 | backend | **Zůstává** |
| `lapce` | 7 552 | aplikace | **Přepsat**; start a logování zůstává |
| `proxy` | 7 261 | backend | **Zůstává** bez `bridge.rs` a `agent.rs`; opravy hledání, patch, worktrees |
| `markdown` | 6 621 | doména | **Nahradit kitem** |
| `language` | 5 961 | backend | **Upravit** tabulku a načítání, `syntax/` nahradit kitem |
| `keypress` | 5 187 | základ UI | **Zahodit**, loader keymap upravit nebo nahradit |
| `rpc` | 4 277 | backend | **Zůstává** bez zpráv agenta a bridge |
| `workflow_ui` | 4 271 | doména | **Zahodit**, nahradí engine z bricks |
| `acp` | 3 408 | backend | **Zahodit** |
| `bridge` | 3 142 | backend | **Zahodit**, nahradí crate `claude-agent` v `sidecar/` |
| `settings` | 3 021 | základ UI | **Upravit**: sekce `[agent]` a `[bridge]` pryč, motivy Lapce pryč, dvě vrstvy |
| `terminal_view` | 2 557 | doména | **Přepsat** kreslení, záložky a rozdělení **Nahradit kitem**, tabulky kláves upravit |
| `mermaid` | 1 816 | – | **Zůstává** |
| `jsonrpc` | 1 489 | backend | **Zahodit** (sloužil jen `acp` a `bridge`) |
| `app_types` | 1 420 | základ | **Upravit** |
| `buffer` | 1 198 | backend | **Zůstává** |
| `ui` | 1 160 | základ UI | **Nahradit kitem** |
| `command` | 992 | základ UI | **Přepsat** jako akce |
| `text_util` | 956 | základ | **Zůstává** |
| `db` | 744 | doména | **Zahodit**, nahradí `store` nad SQLite |
| `completion` | 714 | doména | **Upravit** |
| `agent` | 687 | backend | **Zahodit** |
| `find` | 639 | základ | **Nahradit kitem** |
| `debugger` | 611 | doména | **Odložit** |
| `paths` | 554 | – | **Upravit**: všechny složky pod `~/.aigent` |
| `pty` | 429 | backend | **Zůstává** |
| `terminal` | 364 | doména | **Zůstává** |
| `tip` | 258 | základ UI | **Nahradit kitem** |
| `encoding` | 207 | – | **Zůstává** |
| `math` | 184 | – | **Zůstává** |
| `http_client` | 156 | – | **Zůstává** |
| `meta`, `release_channel` | 194 | – | **Zůstává** |
| `common` | 124 | doména | **Zahodit** (nahradí `AppState`) |

Řádky jsou včetně testů uvnitř souborů, bez složek `tests/`.

## Příloha F: zdroje

- Podrobné zprávy z průzkumu s odkazy na řádky kódu: `~/code/ade/gpui/var/research/` (mimo git,
  anglicky): `a-editor.md`, `b-backend.md`, `c-shell.md`, `d-agent.md`, `e-kit-editor.md`,
  `f-terminal-licences.md`, `g-kit-shell.md`. Vznikly před zadáním z kapitoly 2. Co říkají
  o bridgi, ACP a panelu Workflows, popisuje kód, který mizí.
- Aigent před přepisem: tag `floem-final`. Dokumentace chování: `docs/agent-panel.md`,
  `docs/projects.md`, `docs/decisions.md`, `docs/testing.md`, `docs/crates.md`.
- PoC: `~/code/ade/gpui`, jeho `CLAUDE.md` a obrázky stránek z `task app:preview`.
- `claude-agent`: `~/code/ade/claude-agent` (po fázi 0 `sidecar/`), jeho `README.md`, `crate/src`
  a `crate/examples`.
- Zed: `~/code/ade/zed-fork/crates`.
- Kit: `~/.cargo/registry/src/*/gpui-kit-1.2.0`, `gpui-base-1.2.0`, `gpui-component-1.2.0`.
