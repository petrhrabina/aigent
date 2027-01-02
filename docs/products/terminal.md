# Terminál

Shelly a úlohy z Taskfile ve spodním panelu, se záložkami a rozdělením oběma směry. Běží dál, i když je panel schovaný nebo je vidět jiný workspace.

## Ovládání

| Klávesa | Co udělá |
| --- | --- |
| `cmd-j` | ukáže nebo schová spodní panel, poprvé v něm otevře terminál |
| `cmd-t` | nová záložka |
| `cmd-d`, `cmd-shift-d` | rozdělí doprava a dolů, nový shell začne ve stejné složce |
| `ctrl` a šipka | rozdělí na tu stranu, s `shift` posune předěl |
| `cmd-shift-enter` | ukáže jen skupinu záložek, ve které uživatel je, a zase všechny |
| `cmd-shift-[`, `cmd-shift-]`, `ctrl-tab` | předchozí a další terminál |
| `cmd-w` | zavře terminál |
| `cmd-f`, `cmd-e`, `cmd-g` | hledá, hledá označený text, další nález |
| `cmd-k` | smaže obrazovku i historii |
| `cmd-up`, `cmd-down` | předchozí a další příkaz v historii |
| `alt` nebo `cmd` a šipka, `backspace`, `delete` | pohyb a mazání po slovech a řádcích |

- Všechny klávesy jsou v [defaults/keymap.toml](../../defaults/keymap.toml) s místem `Terminal`. `tab`, `ctrl-g`, `ctrl--`, `f7` a `alt-f5` patří programu v terminálu, ne oknu.
- **Option píše znak klávesnice**, třeba `@` a `{` na české. Meta je jen tam, kde klávesa žádný nemá, jinak by nešly psát závorky.
- **Úlohy** spustí nabídka v titulku okna nebo paleta s předponou `/`. Seznam dává program `task`, takže obsahuje i úlohy z `includes`. Když chybí, okno to jednou řekne.
- **S `cmd` je odkaz i cesta k souboru**, s řádkem a sloupcem, jak je píše překladač, `tsc`, PHP, Python a `grep -n`. Podtrhne se jen to, co na disku opravdu je, složka ne. Relativní cesta platí od složky, kde je shell teď, u úlohy od té, kde začala. Cesta s mezerou musí být v uvozovkách.
- **Vložení textu, který by sám spustil příkaz,** se napřed zeptá.
- Soubory přetažené do terminálu se zapíšou jako cesty.
- Vzhled, historii, shell a oznámení popisuje [Nastavení](settings.md#nastavení).

## Kdy terminál skončí

- **Shell, do kterého uživatel psal, se po svém konci zavře.** Úloha, shell ukončený signálem a shell, do kterého nikdo nepsal, zůstanou i s výstupem a kódem. Po posledním terminálu se panel schová.
- **Před zavřením se okno ptá jen na program v popředí a na běžící úlohu.** Procesy na pozadí nehlásí, byly by mezi nimi i pomocníky z profilu shellu.
- **Se zavřeným terminálem skončí všechno, co v něm běží**, i na pozadí a po `nohup`: napřed `SIGHUP`, po 120 ms `SIGKILL`. Víc času není, GPUI dává konci aplikace 200 ms. Co má přežít, patří do `tmux`.
- **Po restartu se vrátí rozložení s novými shelly** ve složkách, kde shelly naposledy byly. Úlohy se nevrací, samy by se pustit neměly.

## Oznámení

Oznámení macOS přijde, když příkaz nebo úloha běžely aspoň `terminal.notify_after_seconds`, nebo když si o něj řekl program (OSC 9 a 777, na nastavení nezávisí). Jen tehdy, když uživatel v tom terminálu není. Posílá je `workbench/src/notices.rs`.

- V textu je jméno úlohy nebo složka shellu, výsledek a doba. Příkaz, výstup ani titulek terminálu v něm nejsou, shelly do titulku příkaz píšou.
- Text od programu se vypíše bez neviditelných znaků a pod jménem terminálu, aby se nevydával za jiný.
- Nové oznámení terminálu nahradí jeho předchozí. Klik ukáže okno, workspace a terminál.
- Funguje jen v nainstalované aplikaci, z `task run` macOS nic nepřijme.

## Emulátor

Terminál řídí knihovna Ghostty `libghostty-vt`. Umí jen terminál, okno a kreslení jsou naše: celé `libghostty` kreslí do vlastního okna macOS, přes které by GPUI nic nenakreslilo.

- **Verze** knihovny je v `.githooks/scripts/ghostty-library.sh` a obálky pro Rust v kořenovém `Cargo.toml`, mění se spolu. Obálka nemá stabilní rozhraní, proto je na pevném commitu. Knihovna se stahuje hotová od autorů a ověřuje se její otisk, překlad ze zdrojů by potřeboval Zig.
- **Emulátor má vlastní vlákno.** Dostává příkazy a vrací snímek obrazovky, další až po nakreslení posledního. Skrytý terminál výstup čte, ale nic nekreslí.
- **Rychlý výstup se brzdí:** emulátor hlásí, kolik bajtů zpracoval, a `pty` přestane číst, když je napřed o 512 kB. Program pak čeká v zápisu a `ctrl-c` projde hned.
- **Disku se na cesty ptá vlákno emulátoru**, jen když je `cmd` nad textem, a na jeden text jednou, dokud nepřijde další výstup.
- **Dvojklik určuje systém**, počet kliknutí se emulátoru předá z události.
- **Schránka:** program do ní smí zapsat (OSC 52), ale ne ji číst.

## Kreslení

- Text se kreslí po bězích stejného stylu přes `canvas` z GPUI.
- Rámečky a bloky se kreslí jako tvary, ne písmem, takže na sebe navazují při každé výšce řádku.
- Okno je v prostoru Display P3 a terminál do něj převádí své barvy ze sRGB. Jinak by byly sytější než v Ghostty.
- Kurzor ve výchozím nastavení nebliká, okno se v klidu nekreslí.
- Časy hlídá `task speed`, viz [Meze rychlosti](../architecture/testing.md#meze-rychlosti).

## Programy a shell

- **Programům se terminál hlásí jako `ghostty`** (`TERM_PROGRAM`), aby poznaly, co umí. `TERM` je `xterm-ghostty` jen s nainstalovanou aplikací Ghostty, jinak by ho systém neznal.
- **Integrace se zsh** se bere z nainstalované aplikace Ghostty. Její skripty jsou pod GPL, proto se jen čtou a do repozitáře nepatří. Bez ní nefunguje skok na příkaz, kurzor na kliknutí ani oznámení o konci příkazu.
- **Shell se spustí, až když je terminál vidět**, do té doby není známá jeho velikost. Na prostředí uživatele nečeká, přihlašovací shell si ho udělá sám. Úloha na něj čeká, podle něj se hledají programy.
- **`pty` má na terminál tři vlákna:** čtení, zápis a čekání na konec. Zapisovač `portable-pty` při svém zániku pošle konec řádku a tím by spustil rozepsaný příkaz, proto zaniká až po konci programu.
- **Křížek v názvu záložky je vlastní tlačítko.** Ten z `DockArea` by zavřel bez otázky.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `terminal` | otevřené terminály, emulátor Ghostty, odkazy a oznámení |
| `terminal_view` | kreslení, klávesy, myš a hledání |
| `pty` | procesy terminálů |
| `taskfile` | seznam úloh složky |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
