# Jazykové servery a pluginy

Co o kódu ví jazykový server: našeptávání, definice, reference, formátování a problémy. Servery spouští pluginy, jejich instalaci a nastavení popisuje [Nastavení](settings.md#pluginy).

## Co umí

| Co | Klávesa |
| --- | --- |
| našeptávání, i s doplněním importu | samo, `ctrl-space` |
| parametry funkce, popis jména | samo, `cmd-shift-space` a `cmd-k cmd-i` |
| definice | `f12` |
| reference, implementace, definice typu | `shift-f12`, `cmd-f12`, `cmd-k cmd-t` |
| symboly souboru a projektu | `cmd-shift-o`, `cmd-t` (v terminálu otevře terminál) |
| přejmenování, akce v kódu | `f2`, `cmd-.` |
| formátování souboru a výběru | `alt-shift-f`, `cmd-k cmd-f` |
| problémy | `cmd-shift-m` |
| nový start serverů | `cmd-k cmd-r` |

Nápovědu k typům a parametrům (inlay hints) a barvy podle významu jmen doplní server sám.

- **Skok si pamatuje místo v souboru**, šipka zpět se vrátí na řádek a sloupec.
- **Reference jsou vždy seznam** v levém panelu. Definice, implementace a typy jen tehdy, když jich je víc, jediná je rovnou skok. Řádky otevřených souborů jsou z editoru, zavřených z disku. Seznam má nejvýš 2000 míst.
- **Formátování před uložením** zapíná `editor.format_on_save`. Server na něj má 1,5 s. Když neodpoví, odmítne nebo se text mezitím změní, uloží se text, jak je.
- **Problémy jsou jen to, co server poslal sám.** Bez otevřeného souboru jazyka žádný server neběží a seznam je prázdný. Hinty a poznámky jsou schované za tlačítkem s počtem, `rust-analyzer` jich má stovky.

## Kdy server běží

- **Spustí ho první otevřený dokument jeho jazyka.** Otevření složky přečte jen popisy nainstalovaných pluginů.
- **Skončí 2 minuty po zavření posledního souboru jazyka.** Při startu čte celý projekt a zavřít a otevřít soubor je běžné.
- **Servery složky skončí 10 minut poté, co ji okno nepotřebuje** (`lsp::ServedFolders`). Potřebuje ji hlavní složka, složka nástrojů a složky záložek workspace na očích. Otevřený dokument jinde servery nedrží ani nespouští a řekne si o ně po návratu. Jinak by každý odložený workspace držel gigabajty.
- **Spadlý server se sám nespustí.** Okno to řekne jednou pro všechny složky a spustí ho až uživatel. Server, který padá na souboru, by padal dál.
- **Konec serveru** je `shutdown` (čeká se 2 s), `exit` (1 s) a teprve pak kill. Konec aplikace počká na všechny nejvýš 4 s.
- **Dokument nekončí se servery své složky** (`lsp::ToldDocument`). Další úprava nebo otázka spustí nové a ty dostanou celý text. Uložení ani sledování souboru na serverech nestojí.

## Text a otázky

- **Servery slyší o dokumentu z vlákna souboru a otázky jdou stejnou frontou.** Odpověď tak patří k textu, nad kterým otázka vznikla.
- **Okno se ptá jen na dnešní text.** Změna textu starší otázku zruší i u serveru a pozdní odpověď se zahodí. Bez odpovědi do 30 s se otázka zruší.
- **Našeptávání se ptá hned**, na místo kurzoru se kit ptá po 100 ms, barvy po 300 ms klidu a inlay hints po 600 ms.
- **Pozice v UTF-16** převádí `document` u odpovědí a `lsp` u úprav pro servery, obojí přes `encoding`. Osamělé `\r` je podle protokolu konec řádku, podle kitu ne: server proto u takového souboru dostává celý text a problémy v něm můžou být o řádky vedle.
- **Problémy chodí po jednotlivých serverech.** Každý mluví o své verzi textu a sloučený seznam by je míchal. Seznam se obnovuje nejvýš jednou za 300 ms.
- **Problémy od `rustc` a `clippy` se posouvají od uložené verze textu.** Mluví o souboru na disku, i když je server pošle s číslem dnešního textu.

## Našeptávání

- **Seznam se zužuje v okně**, dokud uživatel píše stejné slovo. Kit neřadí ani nefiltruje a menu by se s každým písmenem zavřelo. Když server řekne, že seznam není celý, ptá se okno znovu a do té doby ukazuje zúžený.
- **Kterou položku uživatel přijal, kit neříká.** Položka proto nese prázdné úpravy na začátku souboru a jejich počet je její pořadí. Poznat ji podle textu nejde, `HashMap` je ve dvou crates.
- **Import** přijde až po slově a je to vlastní krok zpět. Okno se na něj ptá u položek s polem `data`, i když server tvrdí, že položky nedoplňuje: `rust-analyzer` to hlásí, a přitom import pošle jen takhle.

## Úpravy od serveru

- **Úprava více souborů nikdy nezapisuje na disk.** Zavřené soubory se otevřou jako záložky a zůstanou neuložené, aby šla vrátit. Server se pak zeptá znovu, protože předtím mohl znát jiný text z disku. Změní se všechny soubory, nebo žádný, v každém jako jeden krok zpět.
- **Vytvoření, přejmenování a smazání souboru se odmítne** celé i s úpravami textu a okno to řekne.
- **Server smí sám měnit soubory (`workspace/applyEdit`), jen dokud běží příkaz, který uživatel vybral.**
- **Úprava celého textu se rozloží na nejmenší části.** Některé servery posílají celý soubor jako jednu úpravu a kurzor by skočil.

## Barvy podle významu

Jsou to dekorace, ne barvy z traitu kitu pro sémantické tokeny. Ten si je drží podle řádků a po každém Enteru by pod kurzorem problikly, dekorace se posouvají s textem. Barví se jen jména, která gramatika nerozliší.

## Pluginy

- **Pluginy jsou ve formátu Lapce**, program ve WASM a `volt.toml`. `lsp` zná pluginy jen jako trait `Plugins`: běžící servery a texty drží `lsp`, kdy se plugin spustí a kdy skončí, rozhoduje `plugin`.
- **Co je nainstalované, vypnuté a odebrané, má jednoho vlastníka pro všechny složky** (`plugin::LocalPlugins`). Složce řekne, co nabízí a co zastavit, složka mu hlásí, co běží a co selhalo.
- **Výběr uživatele je v `plugins/.choice.json`**, ne v `settings.toml`: mění ho okno, ne člověk.
- **Plugin se o souborech dozví, až když řekne, co umí.** Do té doby ho složka drží mezi čekajícími a pak mu pošle otevřené soubory s textem, který mají v tu chvíli.
- **Plugin pro jazyk spustí jen dokument v tom jazyce.** `workspace-contains` se hledá ve složce jen pro pluginy bez jazyka a jen jednou.
- **Instaluje se z kopie archivu.** Otisk se počítá z ní a ta se i rozbalí, takže ji mezitím nikdo nevymění. Archiv, ze kterého by cokoli vedlo ven ze složky pluginu, i přes odkaz, se odmítne celý.
- **Plugin, který něco nahrazuje,** starý odebere dřív, než se nový spustí. Když uživatel starý vypnul nebo odebral, nepřijde ani nový.
- **Změněný seznam se pozná podle času a délky `index.toml`** s dalším otevřeným souborem. Složka se nesleduje.
- **Plugin, který je sám serverem, selhal, když jeho program skončí.** Servery, které jiný plugin spustil, běží bez něj dál a selhání to není.
- **Přeložený WASM drží mezipaměť wasmtime** ve složce `plugins/.compiled`. Ve složce pluginu být nesmí: do té plugin zapisuje a přeložený kód běží mimo ochranu WASM.
- **Když chybí plugin pro Rust, TypeScript nebo JavaScript**, je to jednou v deníku problémů.

Zprávy se servery nejsou v logu celé, jen metoda, velikost a doba, protože je v nich text souborů.

## Co neumí

Hierarchii volání, code lens a ladění. Plugin, který chce zaregistrovat debugger, dostane prázdnou odpověď, aby na tom neskončil i jeho jazykový server.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `lsp` | servery, problémy, symboly a otázky nad dokumentem |
| `lsp_view` | stránka problémů a panel s místy v kódu |
| `plugin` | pluginy, které servery spouští |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
