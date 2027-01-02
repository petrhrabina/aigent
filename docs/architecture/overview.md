# Architektura

Aigent je malé, ale funkční IDE a nad ním vrstva pro práci s agenty: workspaces a projekty, rozhovory s Claudem, stránky
a workflows. Přednost má rozhovor s Claudem. Je jen pro macOS, `cfg` podle systému odmítne `cargo xtask lint`.

Kód se dělí podle částí aplikace, ne podle vrstev. Část je to, co uživatel umí pojmenovat: git,
hledání, terminál, stránky, workflow. Všechno, co část potřebuje, je v jejím crate: typy, pravidla,
přístup k datům i živý stav. Změna jedné části tak nepřekládá ostatní. Vzorem je Zed, jeho kód se ale [nekopíruje](code.md#licence).

Části jsou `workspace`, `project`, `worktree`, `thread`, `workflow`, `page`, `record`, `document`, `lsp`,
`plugin`, `git`, `explorer`, `search`, `terminal`, `taskfile` a `settings`. Co který crate dělá, je v [crates.md](crates.md).

Tohle je stavba kódu. Start, data na disku, databázi a logy popisuje [runtime.md](runtime.md), pravidla psaní [code.md](code.md).

## Pojmy

| Pojem | Co to je |
|---|---|
| Workspace | složka, ve které se pracuje, se záložkou nahoře: repozitář, nebo jeho worktree. Má vlastní soubory, git, terminály a threads |
| Repozitář | hlavní složka (`Workspace::owner`). Patří jí projekty, stránky, záznamy, workflows a běhy, její worktrees je mají společné |
| Worktree | složka s vlastní větví, vzniká a zaniká. Otevřený worktree je workspace |
| Project | větší celek práce: jméno, popis a stránky o něm. Je v panelu Pages, threads ani běhy nemá |
| Thread | rozhovor s Claudem ve složce. Je v záložce otevřeného worktree, ve kterém běží, jinak u repozitáře (`thread::home`) |
| Agent | agent uvnitř workflow, řídí ho program |
| Běh | jeden průchod workflow. Pracuje ve složce záložky, ze které se spustil |
| Draft | `workflow::Draft`: workflow otevřené v editoru, žije jako jeho záložka (`TabKind::Workflow`) |
| View | co ukazuje záložka stránky (`window::View`): přehled, stránka dokumentace, workflow, problémy, nastavení |
| Panel | co je vlevo vedle lišty ikon (`window::Panel`): soubory, hledání, změny, reference, stránky, workflows |
| Profile | složka Claude Code a presety, které se v ní nabízejí, z `settings.toml`. Thread si pamatuje svůj |
| Preset | pojmenovaná volba modelu, úsilí a režimu Clauda |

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
  `test-support` (`FakeShell`). Okno zkouší jeden vymyšlený svět, který umí traity všech částí:
  `FakeWorld`.
- **Stav drží část, ne okno.** Kdo ho potřebuje, dostane entitu, čte ji a poslouchá její události.
  Společný výčet událostí není.
- **Chyba patří části.** `<část>::Error` přes `thiserror` jmenuje, co se očekává: soubor není, git
  odmítl, jméno je obsazené. Chyba v logice není hodnota, program na ní spadne přes `assert!` nebo
  `expect` s větou, proč nemůže nastat. `anyhow` není typ chyby knihovny.
- **Volání ven zapisuje `diagnostics::Call`** a akci uživatele `diagnostics::note`. Chybu části ukáže okno jako `Notice`.
- **Co není nabízené, je `None`.** Okno bez terminálu nedostane entitu terminálu a na nic se jí nezeptá.

## Kdo na kom závisí

```mermaid
flowchart TB
    app[app: skládá části a okno]
    workbench[workbench: skořápka okna]
    view[část_view: kreslení]
    ui[ui: sdílené prvky vzhledu]
    window[window: stav okna]
    part[část: data, pravidla, stav]
    io[fs, process, db, http_client]
    app --> workbench --> view --> window --> part --> io
    view --> ui
    view --> part
    app --> window
```

Šipka `část_view` → `window` je dnešní stav a postupně mizí, bez ní jsou `git_view` a `page_view`. Cíl je
v [Události a příkazy](#události-a-příkazy).

- `<část>` nezávisí na žádném `*_view`, na `ui`, `workbench` ani `app`.
- `<část>_view` nezávisí na jiném `*_view`, stav jiné části čte z její entity. Výjimka jsou přehledy
  (`sidebar`, `overview`), které skládají panely, řádky a ikony více částí.
- `window` drží, co je otevřené, kde uživatel je, cestu zpět a otázky před zavřením. Spojuje entity
  částí a říká jim, nad čím pracují. `LocalParts` v něm skládá skutečné implementace.
- `workbench` kreslí okno: záložky, panely, stavový řádek, paletu, menu a klávesy.
- `app` je binárka: otevře databázi, prostředí shellu a log, vyrobí `LocalParts` a dá je oknu.
- Kruh mezi crates nejde přeložit, kruh mezi moduly odmítne `cargo xtask lint`.
- Změna crate přeloží znovu všechny, které na něm stojí, i nepřímo. Kolik jich je, hlídá pravidlo
  `rebuild-count`: číslo v `xtask/rebuilds.txt` smí jen klesat.

Nahoře v okně jsou dvě řady záložek: workspaces se stavem svých threads, worktree hned za svým repozitářem, a pod
nimi větev jako text a threads vybraného workspace. Na levém okraji je lišta ikon, která přepíná panely a je vidět,
i když je panel schovaný. Střed má vlastní pruh záložek, první je vždy stránka a zavřít nejde. Thread není stránka,
je v panelu vpravo.

## Události a příkazy

- **Událost** je fakt, který se stal. Má jméno v minulém čase (`Committed`, `FileClicked`), patří
  odesílateli a ten neví, kdo poslouchá ani co s ní udělá.
- **Příkaz** má jednoho příjemce a čeká splnění. Je to volání metody (`documents.open(path)`), ne
  událost. „Otevři soubor“ je příkaz.
- **Společný výčet událostí není**, každá část má vlastní.
- **Reakce jedné části na událost druhé** se zapisují jen ve `window` a `workbench`. Části o sobě
  nevědí.
- **Panel (`*_view`) nezávisí na `window`.** Dostane entitu své části a hodnoty, které potřebuje,
  a co uživatel udělal, oznámí jako fakt. Rozhodne `workbench`. Je to cíl, zatím ho splňují `git_view` a `page_view`.
  Návrat závislosti odmítne `rebuild-count`.

```mermaid
flowchart LR
    panel[panel: část_view]
    workbench[workbench: rozhodne]
    part[část: stav]
    panel -- událost: co uživatel udělal --> workbench
    workbench -- příkaz: volání metody --> part
    part -- událost: co se změnilo --> panel
```

### Panel bez okna

Vzor je `git_view::ChangesPanel`, s oknem ho spojuje `workbench/src/panels.rs`.

1. **Panel vyrobí `workbench`** a dá mu entitu jeho části. Entitu panel sám pozoruje a volá: co se týká
   jen jeho části (zařadit do commitu, commitnout), přes `workbench` nejde.
2. **Hodnotu, která není v entitě části,** dostane metodou `set_…`. Volá ji `follow`, hned a po každé
   změně `WindowState`. Metoda hodnotu porovná a `notify` zavolá, jen když je jiná, takže se panel
   zbytečně nekreslí. Hodnota je malá a panel ji nedopočítává.
3. **Co uživatel udělal a týká se někoho jiného,** pošle panel přes `cx.emit` jako svůj `Event`
   (`FileClicked`). `hear` má jeden `match` pro každý panel a v něm volání metod `WindowState`.
4. **Kdo panel jen umístí** (`sidebar`), dostane hotový `AnyView` a jeho crate nezná.

| Co nese | Čím | Kde |
|---|---|---|
| událost | `cx.emit` a `cx.subscribe` | ve vlákně okna, mezi entitami |
| událost | `events::Sender` z našeho crate `events` | mezi vlákny |
| příkaz | volání metody | ve vlákně okna |
| příkaz | kanál (`crossbeam-channel`) jako fronta příkazů | pro vlákno, které je plní |

Jména, která pravidlo porušují a přejmenují se později: `document::Event::Show` a `Choose` a
`sidebar::TreePanelEvent::Open` a `OpenHome`. Jsou to příkazy zapsané jako události.

## Přístup ven má jedno místo

| Co | Kdo smí | Kdo to hlídá |
|---|---|---|
| soubory (`std::fs`) | `fs`, i v testech | `clippy.toml` |
| spuštění programu (`std::process::Command`) | `process`, terminál přes `pty` | `clippy.toml` |
| databáze | `db`, dotazy na svoje tabulky mají části | závislost na `rusqlite` |
| síť | `http_client` | závislost na `reqwest` |
| proměnné prostředí procesu | nikdo je nemění, uživatelovy dává `process` | `clippy.toml` |

Jak tyhle crates fungují, je v [runtime.md](runtime.md).

- **Funkce v `fs` jsou z `fs-err`:** chovají se jako ty ze `std` a jejich chyba jmenuje soubor. Trait nad diskem
  s falešným diskem v paměti není, falešné jsou celé části.
- **Skutečné části skládá `window::LocalParts`, vymyšlené `fake_world`.** Obojí vrací stejné `Parts`.

## Co se ze Zedu nebere

- `project`, který drží stav gitu, serverů, souborů a úloh v jednom crate.
- `util`, `zed_actions` a crates `*_core`: jméno neříká, co v nich je.
- `anyhow` jako typ chyby knihovny.
- `fs` bez kontroly. Zed na něj jen spoléhá, u nás ho hlídá clippy.
