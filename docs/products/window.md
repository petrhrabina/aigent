# Okno

Aplikace má jedno okno. Drží, co je otevřené, a po restartu se vrátí na své místo.

## Rozložení

- **Titulek okna:** záložky workspaces, vlevo přepínač sidebaru a šipky zpět a vpřed, vpravo paleta, úlohy z Taskfile a nabídka aplikace.
- **Druhá řada:** větev, nad kterou pracují nástroje, a záložky threads vybraného workspace.
- **Levý panel (`cmd-b`):** projekty a worktrees, nebo Explorer, Search, Changes, Pages a Workflows.
- **Střed:** první záložka je vždy stránka a zavřít nejde, za ní jsou soubory, diffy a rozepsaná workflows. Nastavení a seznam problémů jsou také stránka, takže je opustí šipky zpět a vpřed.
- **Spodní panel (`cmd-j`):** [terminály](terminal.md).
- **Pravý panel (`cmd-alt-b`):** jeden [thread](threads.md).
- **Stavový řádek:** chyby a varování v kódu, co dělá jazykový server, místo kurzoru, odsazení, konce řádků a jazyk.

## Paleta

`cmd-p` hledá soubory, `cmd-shift-p` příkazy. Režim určuje první znak:

| Předpona | Co nabízí |
| --- | --- |
| žádná | soubory |
| `>` | příkazy |
| `@` | threads, i archivované a z jiných workspaces |
| `:` | projekty a workspaces |
| `/` | úlohy z Taskfile |
| `#` | text v souborech |
| `+` | řádek otevřeného souboru, `120` nebo `120:8` |
| `=`, `%` | symboly souboru a celého projektu |
| `*` | motivy |
| `?` | seznam režimů |

- **Příkaz, který zrovna nemá co dělat, v paletě není** a jeho klávesa nic neudělá. Rozhoduje o obojím stejná funkce (`is_offered`).
- **Po zavření palety se focus vrátí tam, kde byl.**

## Workspace mimo dohled

- **Workspace zůstane, jak ho uživatel opustil** (`window::Desk`): záložky s dokumenty, stránka, projekt, panel, thread, worktree nástrojů i historie. Automatické ukládání a sledování disku jedou dál, diff se mimo dohled nečte.
- Rozbalené složky v panelech a výsledky hledání se nedrží.

## Co přežije restart

- **Jeden záznam `layout` v databázi:** místo okna, otevřený panel, sbalený sidebar, spodní panel, rozměry, rozložení terminálů, poslední workspace a v každém workspace thread a worktree. Zapisuje se 500 ms po změně a na konci aplikace.
- **Thread se otevře, jen když byl otevřený i na konci.** Claude se tím nespustí.
- **Otevřené soubory restart nepřežijí.**
- **Chybějící pole má výchozí hodnotu.** Záznam, který nejde přečíst, je jen varování v logu a platí celý výchozí: okno se otevře a nic se neztratilo.
- **Místo okna drží UUID obrazovky**, její číslo se po restartu systému mění. Když obrazovka chybí nebo by z horního okraje nebylo vidět aspoň 100 × 20 bodů, okno se otevře uprostřed.

## Otázka před zavřením

- **Jedna otázka na všechno, co by se ztratilo:** neuložené texty ze všech workspaces, threads, kde Claude pracuje, programy v terminálech a běžící workflows. Thread v klidu nejmenuje.
- **Ptá se konec okna, odebrání workspace nebo worktree a zavření záložky.** Na co uživatel jednou odpověděl, se během téhož zavírání neptá znovu.
- **Okno se zavře, až doběhne rozdělané uložení**, jinak by konec procesu uťal zápis v půlce.
- **Ptá se i Quit v Docku a odhlášení.** Delegát GPUI nemá metodu `applicationShouldTerminate:` a systém by aplikaci hned ukončil, proto ji `app/src/quit.rs` do třídy přidá za běhu přes `objc2`.

## Kreslení

- **Pohled se nestaví znovu, dokud sám neřekne `notify`.** Platí to pro sidebar, střed a thread, jinak by je každé písmeno v terminálu postavilo celé.
- **V klidu se okno nekreslí.** Kurzor v textovém poli přestane po 10 s nečinnosti blikat.
- **Ikony souborů** jsou ze Seti UI (MIT), přímo v programu a v barvách motivu. Ostatní dává kit.

Start, log a pád aplikace popisuje [Běh aplikace](../architecture/runtime.md), klávesy a motivy [Nastavení](settings.md).

## Co neumí

Víc oken.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `window` | co je otevřené, kde uživatel je a otázky před zavřením |
| `workbench` | skládá okno: pruhy, panely, záložky, paletu a klávesy |
| `sidebar` | levý panel vybraného workspace |
| `ui` | společné prvky vzhledu |
| `app` | start aplikace |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
