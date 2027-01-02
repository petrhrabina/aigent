# Běh aplikace

Co se děje od startu po konec a kam aplikace ukládá data. Která část smí na disk, k programům a na síť, je v [overview.md](overview.md#přístup-ven-má-jedno-místo).

## Start a konec

1. Zapne se log. Bez něj se nic dalšího nespustí, chyby by se ztratily.
2. Na pozadí se čte prostředí login shellu a otevře databáze.
3. Okno se otevře, až je otevřená databáze, rovnou na svém místě.

- **Když start selže**, řekne to malé okno s důvodem a cestou k logu, i když nejde založit ani log.
- **První panika v běhu ukáže systémové oznámení přes `osascript`**, tedy z jiného procesu, který pád přežije. Podrobnosti má deník problémů.
- **Před koncem** se okno ptá na to, co by se ztratilo, viz [Okno](../products/window.md#otázka-před-zavřením). Pak aplikace dopíše, co čeká na uložení, ukončí programy v terminálech a na jazykové servery počká nejvýš 4 s. GPUI dává úlohám na konci jen 200 ms, proto se na servery čeká synchronně.

## Domovská složka

Všechna data aplikace jsou v `~/.aigent`, pro každý druh sestavení ve stejné. Kdo chce ladit bokem, nastaví `AIGENT_HOME`.

| Co | Obsah |
| --- | --- |
| `settings.toml`, `keymap.toml`, `themes/` | [nastavení uživatele](../products/settings.md) |
| `pages/`, `schema/` | [šablony stránek a schémata](../products/pages.md) |
| `aigent.db` | všechno ostatní, co si aplikace pamatuje |
| `runs/` | co psaly kroky [workflows](../products/workflows.md) |
| `logs/` | log každého běhu a deník problémů |
| `plugins/`, `grammars/`, `bin/` | pluginy, stažené gramatiky, rozbalené programy |

- **Cesty zná jen crate `paths`** a funkci v něm má jen to, co něco čte.
- **Složka se určí při prvním použití a do konce procesu se nemění**, jinak by část souborů zůstala jinde. Relativní `AIGENT_HOME` se počítá od složky, ve které proces běží.
- **Cesta vrací `io::Result`.** Chybu řekne volající: `paths` ji do logu zapsat nemůže, log leží ve stejné složce.

## Databáze

Jedna databáze SQLite, drží ji crate `db`. Tabulky a dotazy patří částem aplikace (`<část>/src/table.rs`).

- **Zapisuje jedno vlákno a každý zápis je jedna transakce** (`Database::write`). Po chybě z něj nezůstane nic.
- **Každé čtení má vlastní spojení jen pro čtení** a nečeká na zápis ani na jiné čtení.
- **Volání čekají na výsledek**, na vlákno okna proto nepatří.
- **Poslední vlastník při zahození počká, až se databáze zavře.** Soubor je pak celý a jde hned otevřít nebo zkopírovat.
- **Kdo změnil data, která vidí stránky,** řekne to přes `Database::tell` jménem pohledu.

### Změna tabulek

Kroky jsou v `db/src/history.rs` v jedné řadě, protože tabulky částí na sebe ukazují. Verze databáze je počet hotových kroků.

- **Vydaný krok se nemění**, nová změna je nový krok na konci.
- **Každý krok je vlastní transakce a běží s vypnutými cizími klíči.** SQLite neumí změnit každý sloupec, tabulka se někdy zakládá znovu a se zapnutými klíči by to smazalo všechno, co na ni ukazuje. Po kroku se proto zkontroluje, že žádný záznam neukazuje nikam.
- **Databázi od novější verze aplikace** starší neotevře.

## Sledování souborů

Sleduje jen `fs::Watches`, jedna sada pro celou aplikaci.

- **Jedna složka má jedno sledování pro všechny.** Kdo se přihlásí k cestě, slyší změny, dokud `Subscription` nezahodí. Soubor ve sledované složce nemá vlastní sledování a to systémové skončí s posledním, kdo ho potřebuje.
- **Každá sledovaná cesta má vlastní watcher z `notify`.** Jeden společný začíná na macOS s každou změnou seznamu znovu a co se změní mezitím, nikdy neohlásí.
- **Funkce odběratele běží na vlákně sady**, hlášení proto jen předá dál.
- **Hlášení se spojují** (`fs::Quiet`): přijdou po 50 ms klidu, nejdéle 500 ms po prvním. Programy soubor často vyprázdní a pak zapíšou.
- **Když systém přizná, že změny ztratil** (`Report::Missed`), čte se všechno znovu.

## Prostředí programů

Aplikace spuštěná z Finderu nemá `PATH` uživatele, její programy by nenašly své nástroje. Prostředí jim proto dává login shell (`process::Environment`).

- **Čte se jednou na pozadí** přes `$SHELL -l -c`. Když aplikaci spustil terminál, prostředí už má a shell se neptá. Po 10 s se shell ukončí, platí prostředí systému a je to v logu.
- **Dostane ho každý spouštěný program zvlášť**, `process::Environment` jde v konstruktoru tomu, kdo programy spouští. Vlastní prostředí aplikace za běhu nemění: čtou ho jiná vlákna a testy by ho nemohly nahradit.
- **Čeká až ten, kdo program spouští.** Jazykový server tak nenaběhne dřív, než je známá `PATH`. Nový shell v terminálu nečeká, prostředí si udělá sám.
- **Proxy server sítě** (`https_proxy`, `no_proxy`) se bere z tohohle prostředí a předává se `http_client`, který sám prostředí nečte.

## Logy

V `~/.aigent/logs` je `run-<čas>.jsonl` pro každý běh a `problems.jsonl` se všemi varováními, chybami a panikami i s tím, co se stalo před nimi. Deník vypíše `task errors`, problémy tohoto běhu jsou i v okně na stránce Problems.

- **Zapisuje se hned a synchronně**, aby poslední řádky přežily pád.
- **Naše crates se zapisují od `DEBUG`, knihovny od `WARN`.** Nový crate patří do `OWN_CRATES`, hlídá to test.
- **Volání části ven** zapisuje `diagnostics::Call` s cílem `aigent::call` a jménem části, pomalejší než 500 ms jako varování.
- **Soukromé věci v logu nejsou:** text zpráv, jména threads, obsah souborů, hledaná slova ani hodnoty proměnných prostředí.
