# Workspaces, projekty a worktrees

Workspace je codebase, se kterou se pracuje. Projekt je dlouhodobý kontext práce v ní a worktree složka s větví, kde se na projektu pracuje.

## Workspaces

- **Každý workspace má záložku v titulku okna**, s barvou a ikonou podle toho, jestli v něm Claude pracuje, čeká, selhal nebo skončil bez dohledu. Přidá se tlačítkem za záložkami, přechází se `cmd-alt-left` a `cmd-alt-right` nebo paletou s předponou `:`.
- **Pořadí se mění po jednom místě**, z nabídky na záložce nebo z palety.
- **Přepnutí se na nic neptá.** Workspace zůstane, jak ho uživatel opustil, viz [Okno](window.md#workspace-mimo-dohled).
- **Když složka není na disku**, workspace v seznamu zůstane. Přehled to řekne a nabídne podívat se znovu nebo ho odebrat. Nástroje nad složkou se do té doby nenabízejí, jinak by každý start zapsal stejné chyby.
- **Odebrání se ptá jen na to, co by se ztratilo:** neuložené soubory, threads, kde Claude pracuje, programy v terminálech a běžící workflows. Složka a rozhovory zůstanou na disku.

Uvnitř:

- Složka se ukládá pod skutečnou cestou (`canonicalize`) jako UTF-8 bez koncového lomítka. Odkaz ani jiná velikost písmen tak nevytvoří druhý workspace.
- **Projekty, worktrees, threads, záznamy a workflows čekají na novém workspace nad stejnou složkou.** Po odebrání a novém přidání jsou zpátky.

## Projekty

- Projekt má jméno, popis, worktrees, threads a [stránky](pages.md). Nezaniká, jen se archivuje. Jméno je ve workspace jen jednou, na velikosti písmen nezáleží.
- **Patří k hlavní složce workspace, ne k jeho id.** Proto ho odebrání workspace nesmaže.

## Worktrees

- **Nový worktree** se zakládá na stránce projektu: větev, která už existuje, nebo nová od zadaného commitu. Obvyklé místo je `.claude/worktrees/<větev>` v hlavní složce, kam je dává i Claude Code.
- **Když to místo git neignoruje**, zapíše ho Aigent do `.git/info/exclude`. Jinak by v hlavní složce byl každý soubor dvakrát, a `.gitignore` patří uživateli.
- **Které worktrees existují, ví git, v databázi je jen jejich projekt.** Worktree z terminálu nebo od Clauda se proto objeví sám. Bez projektu je na přehledu workspace a jde k projektu přesunout.
- **Id worktree je jeho složka.** Jméno v gitu po odebrání dostane jiný.
- **Každý má jeden hlavní thread.** Thread ve worktree patří k projektu toho worktree. Kam thread zařadil uživatel, platí víc než složka worktree, který už zanikl.
- **Záznam složky přežije worktree, ve kterém běžely threads.** Podle něj se najdou jeho rozhovory a zůstanou u projektu, Claude Code sám hledá jen ve worktrees, které git zná teď.
- **Zakládá a odebírá je program `git` na vlákně toho, kdo si o to řekl.** Hook po checkoutu může trvat minuty a nikdo jiný na něj nečeká. Když hook selže, worktree zůstane a je to v deníku problémů.

### Nad čím pracují nástroje

Explorer, hledání, git, úlohy a nové terminály pracují nad hlavní složkou, nebo nad vybraným worktree. Ukazuje ho větev na začátku řady se záložkami threads a tamtéž jde přepnout. Otevřený thread přepne nástroje do své složky. Když worktree zmizí, nástroje přejdou do hlavní složky.

### Odebrání

- **Vždy s jednou otázkou.** Jmenuje změněné soubory, co git ignoruje, commity, ke kterým nic jiného nevede, neuložené texty, Clauda a programy v terminálech. Smazání větve je vlastní tlačítko.
- **Změněné soubory a jednotlivé ignorované jdou napřed do koše**, ignorované složky (`target/`) ne.
- **S odebráním jde i to, s čím uživatel souhlasil.** Když je mezitím změněný další soubor nebo přibyl commit, neodebere se nic. Příznak „vynutit“ by tu chvíli mezi otázkou a odebráním nechránil.
- **Zamčený worktree se neodebere nikdy**, okno řekne důvod. Claude Code zamyká worktree svého agenta, dokud v něm pracuje.
- Odmítne se i worktree se submoduly, s jiným repozitářem nebo worktree uvnitř, ten, který je sám workspace, a ten, kde běží workflow.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `workspace` | seznam workspaces |
| `project` | projekty workspace |
| `worktree` | worktrees, jejich založení a odebrání |
| `overview` | stránka workspace |
| `project_view` | stránka projektu, jeho formuláře a řádek worktree |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
