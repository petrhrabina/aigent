# Architektura

Kód se dělí podle částí aplikace, ne podle vrstev. Část je to, co uživatel umí pojmenovat: git,
hledání, terminál, stránky, workflow. Všechno, co část potřebuje, je v jejím crate: typy, pravidla,
přístup k datům i živý stav. Vzorem je Zed, jeho kód se ale nekopíruje, je pod GPL.

Hotové části: `terminal`, `git`, `search`, `taskfile`, `explorer`, `settings`, `workspace`, `project`, `worktree`, `record`, `page`, `workflow`, `thread`, `lsp`, `document`. Rozdělení ještě neproběhlo celé. Jak jsou crates rozdělené dnes, je v [crates.md](crates.md).

## Jedna část

Část jsou nejvýš dva crates.

| Crate | Co v něm je | Co v něm není |
|---|---|---|
| `<část>` | typy, pravidla jako čisté funkce, trait pro přístup ven, skutečná implementace, falešná za `test-support`, živý stav jako `Entity` s vlastními událostmi, vlastní `Error` | kreslení |
| `<část>_view` | kreslení a stav kreslení: co je rozbalené, kam se posunulo | data, pravidla, volání disku nebo programu |

- **Jméno** crate říká, proč existuje, pokud možno jedním slovem. `domain`, `common`, `core`, `shared`,
  `utils`, `helpers` a `types` neříkají nic a `cargo xtask lint` je odmítne.
- **Pravidla jsou oddělená od přístupu ven.** Co jde rozhodnout z hodnot, je funkce bez disku, sítě
  a času a testuje se bez nich. Trait má jen to, co ven opravdu sahá.
- **Falešná implementace** nedělá nic mimo proces. Co stačí jedné části, je hned vedle traitu za
  `test-support` (`FakeShell`). Okno zkouší jeden vymyšlený svět, který umí traity všech částí, dnes je
  to `MockBackend`.
- **Stav drží část, ne okno.** Kdo ho potřebuje, dostane entitu, čte ji a poslouchá její události.
  Společný výčet událostí není.
- **Chyba patří části.** `<část>::Error` přes `thiserror` jmenuje, co se očekává: soubor není, git
  odmítl, jméno je obsazené. Chyba v logice není hodnota, program na ní spadne přes `assert!` nebo
  `expect` s větou, proč nemůže nastat. `anyhow` není typ chyby knihovny.
- **Co není nabízené, je `None`.** Okno bez terminálu nedostane entitu terminálu. Výčet `Feature`
  a chyba `NotOffered` zaniknou.

## Kdo na kom závisí

```mermaid
flowchart TB
    app[app: skládá části a okno]
    workbench[workbench: skořápka okna]
    view[část_view: kreslení]
    ui[ui: sdílené prvky vzhledu]
    part[část: data, pravidla, stav]
    io[fs, process, db, http_client]
    app --> workbench --> view --> part --> io
    view --> ui
    app --> part
```

- `<část>` nezávisí na žádném `*_view`, na `ui`, `workbench` ani `app`.
- `<část>_view` nezávisí na jiném `*_view`. Stav jiné části čte z její entity.
- `workbench` drží záložky, panely, rozložení, navigaci a otázky před zavřením. O částech ví jen to,
  co je panel, stránka a položka stavového řádku.
- `app` je binárka: vyrobí skutečné implementace, z nich entity a dá je oknu.
- Kruh mezi crates nejde přeložit, kruh mezi moduly odmítne `cargo xtask lint`.

## Přístup ven má jedno místo

| Co | Kdo smí | Kdo to hlídá |
|---|---|---|
| soubory (`std::fs`) | `fs`, i v testech | `clippy.toml` |
| spuštění programu (`std::process::Command`) | `process`, terminál přes `pty` | `clippy.toml` |
| databáze | `db`, dotazy na svoje tabulky mají části | závislost na `rusqlite` |
| síť | `http_client` | závislost na `reqwest` |
| proměnné prostředí procesu | nikdo je nemění, uživatelovy dává `process` | `clippy.toml` |

`process::Environment` je prostředí login shellu. Kdo spouští program, dostane ho v konstruktoru a na
jeho zjištění počká až volání `command`. Prostředí Aigentu se za běhu nemění.

Výjimku mají jen skripty sestavení (`build.rs`), nejsou součást aplikace.

`proxy`, `rpc` a `plugin_host` (20 tisíc řádků z Lapce) rozpustí další plán do `fs`, `git`, `search`,
`lsp` a `pty`.

## Mapa crates

### Části

| Crate | Proč existuje | Odkud | Závisí na |
|---|---|---|---|
| `workspace` | složky, se kterými uživatel pracuje, a jejich pořadí | `domain/workspace`, `store/workspaces`, `app_state/workspaces` | `db`, `fs` |
| `project` | dlouhodobý kontext práce ve workspace | `domain/workspace`, `store/projects`, `backend/projects` | `db`, `workspace` |
| `worktree` | složka a větev, kde se na projektu pracuje | `domain/workspace`, `backend/projects`, `proxy/worktrees` | `git`, `project` |
| `thread` | rozhovory s Claudem: seznam, průběh, fronta, otázky | `domain/thread`, `chat`, `backend/threads*`, `page_tools`, `claude`, `store/threads`, `app_state/threads` | `claude_agent`, `db`, `git`, `page`, `transcript`, `worktree` |
| `workflow` | kroky, které běží bez uživatele, a jejich běhy | dnešní `workflow`, `domain/workflow`, `backend/workflows`, `store/workflows`, `app_state/workflows`, `definition` | `claude_agent`, `db`, `page`, `record`, `transcript`, `worktree` |
| `page` | dokumentace z šablon a dat | `pages`, `domain/page`, `backend/pages*`, `app_state/pages` | `fs`, `record` |
| `record` | záznamy, ze kterých jsou stránky, a jejich schémata | `store/records`, `schema*`, `queries`, `views` | `db`, `fs` |
| `document` | otevřený soubor a co je v něm neuložené | dnešní `document`, `domain/document`, `backend/documents`, `edits`, `app_state/files`, `edits`, `languages` | `fs`, `git`, `language`, `lsp` |
| `lsp` | co o kódu vědí jazykové servery | `domain/server`, `backend/language_server`, `servers`, `app_types`, `app_state/servers`, `symbols`, `places` | `explorer`, `fuzzy`, `root`, `search` |
| `git` | stav repozitáře, změny a commit | `domain/git`, `backend/git`, `app_state/changes` | `process`, `root` |
| `explorer` | soubory složky, nad kterou pracují nástroje, a kdy jsou jiné | `FileEntry`, `backend/lines`, `app_state/code` | `fs`, `root` |
| `search` | hledání v textu a ve jménech souborů | `domain/code`, `backend/search`, `app_state/search` | `fuzzy`, `root` |
| `terminal` | shell a co vypsal | dnešní `terminal`, `domain/terminal`, `backend/terminals*`, `app_state/terminals` | `pty`, `root`, `workspace` |
| `taskfile` | úlohy, které jdou ve složce spustit | `TaskInfo` a `parse_taskfile` z `domain/code` | `process` |
| `settings` | nastavení a klávesy uživatele | dnešní `settings`, `backend/configuration`, `app_state/configuration` | `fs` |

### Na čem části stojí

| Crate | Proč existuje | Odkud |
|---|---|---|
| `fs` | jediný přístup k souborům a sledování jejich změn | `std::fs` ze všech crates, sledování z `backend` |
| `process` | jediné spouštění programů s prostředím login shellu | `app/environment`, `Command` z ostatních crates |
| `db` | spojení se SQLite, vlákno pro zápis a pořadí migrací | zbytek `store` |
| `transcript` | co se v rozhovoru řeklo a udělalo, přečtené ze zpráv Clauda. Čte ho `thread` i `workflow` | `domain/transcript`, `backend/transcript*`, `backend/edits` |
| `root` | jeden proxy pro každou složku: kdy začne, kdy skončí a komu patří jeho zprávy. Zanikne spolu s `proxy` | `backend/handle`, `roots` |
| `events` | jeden něco řekne a slyší to všichni, kdo poslouchají | `domain/event` |
| `keeper` | konec toho, co chvíli nikdo nepotřebuje: proxy složky, session Clauda | `backend/keeper` |
| `loadable` | hodnota, která se načítá, je tu, nebo selhala | `app_state/loadable`, `Listing` z `domain` |
| `fuzzy` | jak dobře slovo odpovídá textu | `text_util` |

`language`, `grammars`, `claude_agent`, `buffer`, `encoding`, `pty`, `paths`, `http_client`, `math`,
`mermaid`, `diagnostics`, `meta` a `release_channel` zůstávají, jak jsou.

### Okno

| Crate | Co kreslí | Odkud |
|---|---|---|
| `git_view` | seznam změn a commit | `sidebar/changes_panel` |
| `search_view` | hledání v souborech | `sidebar/search_panel` |
| `lsp_view` | problémy v kódu a místa, která našel server | `problems_view`, `sidebar/places_panel` |
| `document_view` | editor souboru | `file_view` |
| `diff_view` | změny souboru, z gitu i od Clauda | beze změny |
| `thread_view`, `workflow_view`, `page_view`, `project_view`, `terminal_view`, `settings_view` | svoji část | co o ní dnes ví `ui` (běhy, stav threadu, nástroje) |
| `overview` | stránka workspace | beze změny |
| `sidebar` | levý panel, složený z panelů částí | zbytek dnešního |
| `ui` | tlačítka, formuláře, motiv, ikony, seznam nálezů v souborech, Markdown | bez toho, co zná části |
| `workbench` | skořápka okna | navíc `app_state/data` (pohledy, záložky), `layout`, `actions`, otázky před zavřením |

Zaniknou `domain`, `app_state`, `backend`, `mock_backend`, `store`, `app_types`, `text_util`, `pages`,
`problems_view` a `file_view`. Svět pro testy okna a `task preview` složí `workbench` za `test-support`
z falešných částí.

## Co se ze Zedu nebere

- `project`, který drží stav gitu, serverů, souborů a úloh v jednom crate. U nás je to `app_state`.
- `util`, `zed_actions` a crates `*_core`: jméno neříká, co v nich je.
- `anyhow` jako typ chyby knihovny.
- `fs` bez kontroly. Zed na něj jen spoléhá, u nás ho hlídá clippy.
