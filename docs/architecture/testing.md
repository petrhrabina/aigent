# Testy

Jak se testy píšou a co která část zkouší. Kdy se která kontrola pouští, je v [The way to main](../ci/ci.md), co přesně
dělá, řekne `task --summary <úloha>`.

- **Vybrané testy** pustí `task test -- <část názvu>`, jeden crate `task test -- -p language`.
- **Pravidla pro TypeScript** z `@ph/phcs` jsou v registru, který je jen na počítači autora. Pouští se ručně.
- **Cache** přeložených knihoven ukládá na GitHubu jen `main`, pull requesty z ní čtou.

## Vlny mutants

Workflow Mutants schválně rozbije další kus kódu a Claude dopíše testy tam, kde si toho žádný nevšiml. Pouští ho jen
uživatel, vždy po jedné vlně: `gh workflow run mutants.yml`. Výsledek je pull request, který se po kontrolách sám sloučí.

- **Velikost:** aspoň 100 mutantů z jednoho crate, vždy celé soubory. Jinak `--field size=300`.
- **Doba:** asi hodina a čtvrt a pak CI nad PR. Změřeno na vlně 1: 142 mutantů, testy crate 15 minut, testy okna 39, Claude 19.
- **Ověření:** každý nový test musí na svém mutantovi spadnout, to zkouší workflow a ne Claude.
- **Skutečná chyba:** Claude ji potvrdí testem a opraví. PR se sloučí samo, oprava je v jeho popisu a komentář na ni upozorní. Stejně tak na otázku, kterou neuměl rozhodnout.
- **Kód změněný po vlně** se znovu nezkouší. Soubor se zkusí znovu, když se smaže z `.cargo/mutants-examined.txt`.

| Soubor | Co v něm je |
| --- | --- |
| `.cargo/mutants-order.txt` | pořadí crates: napřed ty, kde se dá ztratit práce |
| `.cargo/mutants-examined.txt` | soubory, které už některá vlna prozkoušela |
| `.cargo/mutants.toml` | mutanty, které žádný test zachytit nemůže, každý s důvodem |

## Meze rychlosti

`task speed` pustí dva příklady v profilu `fastdev` a selže, když je některý čas nad mezí z `.config/speed.toml`. Bez překladu trvá pod minutu. Hlídá hlavně prodlevu mezi klávesou a písmenem v terminálu.

| Příklad | Co měří |
| --- | --- |
| `workbench --example terminal` | celé okno kreslené skutečným písmem do paměti: snímek poté, co terminál vypsal desítky kB, jedno písmeno, a klávesu přes skutečný `/bin/sh` až po nakreslený snímek s jejím písmenem (300 kláves, medián a 95 %). Klávesu měří třikrát: samotnou, když se zároveň ukládá soubor 15 MB, a když sousední terminál vypisuje `yes` |
| `window --example folder_speed` | části nad skutečnou složkou bez okna: klávesa a její echo, uložení 15 MB, seznam souborů, hledání a git |

- **Co hlídá:** čas, který mezi klávesou a písmenem stráví náš kód: cesta klávesy do shellu, emulátor, stavba a kreslení okna.
- **Co nehlídá:** čekání na obnovení displeje a práci grafické karty. Okno se kreslí do paměti a hned, jak je co kreslit. Na obrazovce je prodleva delší o čekání na další snímek displeje.
- **Čísla závisí na tom, co počítač zrovna dělá.** Proto je úloha poslední v `maintenance` a ručně se pouští, když nic jiného neběží. Meze mají rezervu, zhruba dvojnásobek naměřeného.
- **Změna meze:** číslo v `.config/speed.toml` je v milisekundách a nad ním je poznámka, co bylo naměřeno. Kdo ho mění, přepíše i poznámku a v commitu napíše proč. Mez klávesy nesmí být nad 8 ms. Měření bez meze se jen vypíše, mez pro měření, které neexistuje, úlohu shodí.
- **Jen čísla** bez mezí vypíše příklad sám: `cargo run --profile fastdev -p workbench --example terminal`. S mezemi má za `--` argument `--limits .config/speed.toml`.
- **Nové měření** je volání `Limits::say(jméno, popis, časy)` v příkladu a tabulka `[příklad.jméno]` v souboru mezí. Společný kód je v `crates/window/examples/support/limits.rs`.

Kolik snímků okno nakreslí mezi klávesou a písmenem hlídá v CI test `a_key_draws_one_frame_and_the_letter_is_in_it`. Že výstup terminálu nestaví znovu sidebar, střed ani thread, hlídá `the_output_of_a_terminal_builds_only_its_screen`.

## Okno

Test otevře celé okno v paměti nad vymyšleným světem z `fake_world`, kliká, píše a čte, co je nakreslené. Čas je falešný a obrazovku nepotřebuje. Vzory jsou v `crates/workbench/tests/ui.rs` (celé okno) a `crates/window/tests/state.rs` (jen stav a akce, levnější).

- **Začni `open(jméno, pořadí workspace, cx)`.** Vrátí `Test` s oknem, stavem, deníkem a světem.
- **Ovládej okno jako uživatel:** `click(id)`, `write(text)`, `press("cmd-p")`, `run(akce)`. Každá po sobě počká, až se vše načte, a okno překreslí. `act` volá metodu stavu přímo a patří jen do přípravy.
- **Čti, co je vidět:** `count(id)` říká, kolik prvků s tím id je nakreslených, `read` čte stav. Vlastní `div`, který má test najít, potřebuje `.test_support()`.
- **Čas posune `pass`** (Claude dojde k dalšímu dotazu nebo na konec) a `cx.executor().advance_clock(…)`. `sleep` do testu nepatří.
- **Skonči `test.capture.expect_errors(&[…])`.** Test selže na každé zapsané chybě, kterou nejmenuješ, i na jmenované, která nepřišla.
- **Svět začíná vždy stejně** a má schválně rozbité položky (`crates/fake_world/src/world.rs`), na nich se zkouší, že se chyba ukáže.
- `gpui-kit` s funkcí `test-support` patří jen do `[dev-dependencies]`.
- **Pohled, který okno drží, se nestaví znovu,** dokud sám neřekne `notify`: sidebar, obsah středu a thread (`kept` ve `workbench`). Test to nepozná, `click`, `press` i `draw` kreslí celé okno znovu. Které pohledy se postavily, říká `ui::take_built()` po kroku, který okno sám nekreslí (`key`, `cx.run_until_parked`): pohled se hlásí přes `ui::built` na začátku svého `render`.
- **Klid zkouší `expect_rest`:** nechá doběhnout animace a pauzy, posune čas o deset minut a selže, když se okno mezitím kreslilo nebo si řeklo o snímek. Kreslení počítá `test.draws`.
- **Rozhovor s libovolnými položkami** dá threadu `FakeWorld::give_items`, vzory položek jsou `every_item` a `long_conversation`. Změna se v okně ukáže nejdřív za 30 ms falešného času.
- **Dialog systému na výběr složky** test zodpoví přes `cx.simulate_path_prompt_response`.

**Vzhled** ukáže `task preview`: nakreslí do `target/preview` stránky nad vymyšleným světem a další (`real-*`) nad skutečnou dočasnou složkou, okno neotevře. Obrázky se zatím s ničím neporovnávají, prohlédni si je. Malé okno a velké písmo: `task preview -- thread 900x600 1.5`. Co v nich musí zůstat na dosah, hlídá `crates/workbench/tests/ui/sizes.rs`.

**Rychlost** velkých souborů a diffů (`-- diff`) změří `cargo run --release -p workbench --example large [-- část názvu]`: otevření, písmeno, vrácení, posun a hledání. Z jejích čísel jsou meze v `document/src/limits.rs` a `LONG` v `diff_view`.

**Rychlost** dlouhého rozhovoru změří `cargo run --profile fastdev -p workbench --example transcript [-- počet položek]`: otevření, snímek, posun, krok streamu a psanou odpověď s pohybem (kolik snímků a co jeden stojí). Kreslí celé okno skutečným písmem, bez okna na obrazovce a bez práce grafické karty. Není to test, čísla závisí na tom, co počítač zrovna dělá.

### Okno nad skutečnými částmi

`crates/workbench/tests/ui/real.rs` otevře stejné okno nad `window::LocalParts` a dočasnou složkou. Části tu mají skutečná vlákna a soubory hlídá systém, takže čas je skutečný. Patří sem jen to, co `fake_world` ukázat nemůže: cesta z disku do okna.

- **Začni `Disk::new()`**, dá testu vlastní domovskou složku, a `open_real(jméno, složky, cx)`, které složky přidá jako workspaces. Další start nad stejnou domovskou složkou je `open_again`. Test je `async`.
- **Na odpověď se nečeká.** Volání části zablokuje vlákno testu, dokud neodpoví, takže po `act`, `click` nebo `draw` je načteno. Platí to i pro první stav gitu.
- **Na událost čekej `test.wait_for(cx, |okno, stav| …).await`.** Kreslí okno každých 10 ms, dokud podmínka neplatí, nejdéle 20 s. Podmínka má být na tom, co je vidět. Změna na disku přijde asi za 0,1 s: sbírá se, dokud není 50 ms klid, nejdéle půl sekundy.
- **Než změníš soubor, nech načíst jeho složku.** Změny v ní se hlásí, až když se na ni někdo zeptal.
- **`expect_errors` tu vidí chyby všech vláken** (`capture_all_threads`). Test proto potřebuje vlastní proces, jak ho dává nextest, `cargo test` na to nestačí.

**Náhodný uživatel** je v `ui/chance.rs`: nad `fake_world` klikne na cokoli nakresleného, pustí nabízený příkaz, zmáčkne klávesu, píše, čeká, odpoví na otázku, změní velikost okna, a jiný program mu mění soubory. Po každém kroku okno kreslí, v deníku není jiná chyba než ty z `EXPECTED` a žádný neuložený text nezmizel bez otázky. Na konci je okno v klidu. Krok se vybírá z toho, co jde zrovna udělat (`possible`), nový druh kroku patří tam. Když projde méně, vypíše test nejkratší cestu slovy. V CI jdou 4 cesty, v úloze `property` o tisícinu `CASES`: sto cest trvá asi 8 minut.

**Dlouhé cesty** přes víc částí jsou v `ui/journeys.rs`: od prvního startu po commit, oprava chyby z terminálu, dva workspaces, worktree, projekt, workflow nad stránkou projektu, hledání, nastavení, profily Clauda, plugin, konec a nový start, a co selže. Všechno se dělá klikáním a psaním a běží nad stejnými částmi jako aplikace (`Computer`), jen bez gramatik ze sítě. Čeká se přes `until`. Pole, jehož text drží někdo jiný (nastavení), piš přes `write_as_the_system`: `write` kreslí dřív, než se o změně kdokoli dozví, a starý text by se vrátil.

**Změny v gitu** jsou v `ui/changes.rs`. Každý test tam běží dvakrát, nad `fake_world` a nad skutečným repozitářem, trait `World` říká, co je na nich jiné. Kdo ve skutečném repozitáři commituje, musí vypnout nastavení gitu uživatele (`World::start` pro `LocalParts`): `GIT_CONFIG_GLOBAL` platí jen pro program `git`, `git2` potřebuje i `set_search_path`. Koš je v testech složka `trash` v domovské složce, do skutečného se nic nedává.

**Terminály** jsou v `ui/terminals.rs`, co dělá emulátor s klávesami, myší, odkazy a obrázky, zkouší testy uvnitř `crates/terminal/src/emulator.rs` a `frame.rs`. Nad `fake_world` hraje shell `FakeShell`: odpovídá na klávesy, `print` do něj vypíše cokoli, `take_written` vrátí, co okno poslalo, a `sleep` v něm běží, dokud nepřijde `ctrl-c`. Emulátor má vlastní vlákno a skutečné hodiny: `draw` a ostatní pomocníci na něj počkají (`Terminal::settle`), po vlastním `cx.run_until_parked` zavolej `test.settle_terminals`. Co je na obrazovce, řekne `Terminal::frame`. Skutečný je `/bin/sh` a zkouší ho hlavně `crates/terminal/tests/local.rs`. Domovskou složku má dočasnou a historii vypnutou, shell uživatele test nikdy nespustí: `LocalParts::new` bez `with_programs` terminály ani úlohy nenabízí. Odpověď shellu pozdrží `hold` a pustí `release`: bez toho odpoví dřív, než to kterýkoli skutečný program stihne, a snímek nakreslený před odpovědí by test neviděl. Klávesu bez snímků okolo pošle `key`, `press` kreslí celé okno před ní i po ní. Rychlost kreslení a kláves změří `cargo run --profile fastdev -p workbench --example terminal`, její meze hlídá `task speed`.

**Jazyky a editor** jsou v `ui/real/languages.rs`: barvy, pravidla úprav, hledání, klávesy editoru a velké soubory.

Skutečné části složené bez okna, tedy worktrees, běhy a threads nad opravdovým repozitářem, zkouší `crates/window/tests/local.rs`. Každá část sama má testy ve svém crate.

### Threads s Claudem

Nic z toho nestojí peníze a nic nečte ani nemění rozhovory uživatele: `CLAUDE_CONFIG_DIR` je vždy v dočasné složce.

- **Clauda hraje `StandInClaude`** (`sidecar/claude/src/testing.ts`), sidecar i SDK jsou skutečné. První slovo zprávy říká, co udělá: `echo`, `write` (píše, dokud ho nikdo nezastaví), `use NÁSTROJ JSON` (ptá se na povolení), `ask [JSON…]` (zeptá se na všechno naráz, s čímkoli, co dotaz může mít, a odpoví rozhodnutími), `form` (formulář MCP serveru), `crash`. Co nabízí za modely, říká proměnná `STAND_IN_ABOUT`, model `refused` odmítne. Program a záznam jeho startů dělá `StandIn`, takže test pozná i to, že se Claude nespustil.
- **Uložené rozhovory** zapíše `Conversations` ve formátu Claude Code. Náhrada sama nic neukládá, takže thread přežije restart jen s konceptem nebo frontou.
- **Kam test patří:** pravidla threadů do `crates/thread/tests/threads.rs`, ovládání Clauda (volby, dotazy, fronta) do `threads/controls.rs`, profily do `threads/profiles.rs`, co je v databázi do `crates/thread/src/table/tests.rs`, cesta do okna do `crates/workbench/tests/ui/claude.rs`. `LocalParts::new` bez `with_claude` threads nenabízí, ostatní testy se tak Clauda netýkají.
- **Skutečný Claude Code proti vymyšlenému API** je v `crates/thread/tests/claude_code.rs`: soubory rozhovorů, jména, archiv, povolení, pokračování, plán, volby, příkazy a zpráva poslaná hned. Claude Code musí být nainstalovaný, přihlášený ne.
- **Rychlost** seznamu stovek rozhovorů a rozhovoru o desítkách MB změří `cargo run --profile fastdev -p thread --example thread_speed`.
- **Rychlost** hledání (seznam souborů, první výsledek, konec, sto tisíc jmen) změří `cargo run --profile fastdev -p search --example search_speed [-- složka]`.
- **Rychlost** částí nad složkou (klávesa v terminálu, i když se ukládá velký soubor, git, seznam souborů, hledání, paměť a vlákna v klidu) změří `cargo run --profile fastdev -p window --example folder_speed [-- repozitář]`. Pracuje v kopii. Její meze hlídá `task speed`.

### Stránky

- **Dotazy šablon** jsou v `crates/record/tests/queries.rs`. Nový způsob, jak přes ně něco změnit nebo přečíst něco soukromého, patří do seznamů v `nothing_can_be_changed` a `what_is_private_cannot_be_read`.
- **Šablony** zkouší `crates/page/tests/pages.rs` nad skutečnou databází: stránka jako data, Markdown pro agenta, skrývání a řádek chyby. Příklad z [pages.md](../products/pages.md) je jeden z testů, takže změna dokumentu mění i jeho.
- **Co se pamatuje a co se po změně řekne**, zkouší `crates/page/tests/library.rs` nad odpověďmi, které počítají dotazy.
- **Soubory, události a výchozí stránky** zkouší `crates/page/tests/local.rs`, nástroje Clauda `crates/thread/tests/pages.rs` se `StandInClaude`: `tool read_page {"page":"prices.mdx"}` zavolá nástroj a odpoví jeho výsledkem.
- **Okno** zkouší `crates/workbench/tests/ui/pages.rs`, sdílené testy nad oběma světy. V `fake_world` je zápis šablony `write_template` a záznamů `write_records`. Druh, do kterého nikdo nic nezapsal, je pro dotaz chyba.
- **View** zkouší `crates/page_view/tests/page_view.rs` nad vymyšlenými daty, bez databáze. Obrázek stránky nakreslí `cargo run --profile checks -p page_view --example page_preview`.
- **Rychlost** nad sto tisíci záznamy změří `cargo run --release -p page --example page_speed [-- počet záznamů]`.

### Workflows

- **Kroky, kontrola a `fetch`** zkouší `crates/workflow/tests/workflow.rs` nad skutečnou databází. Clauda hraje `StandInClaude`: `json {…}` na prvním řádku instrukcí je výstup kroku, `hold on` čeká na zastavení. Server je v testu.
- **Pořadí kroků, souběh a zámky** jsou v `crates/workflow/src/engine/tests.rs` s brickem, který poslouchá test.
- **Nová chyba, kterou má říct kontrola**, je řádek tabulky v `tests/workflow/check.rs`, nové porovnání schémat v `shape.rs`.
- **Příklady z [workflows.md](../products/workflows.md)** jsou test, změna dokumentu mění i jeho.
- **Stránky na vstupu běhu a v kontextu kroku** zkouší `tests/workflow/pages.rs`, kde ve schématu stránka být smí `src/given.rs`.
- **Editor, start a běh v okně** zkouší `crates/workbench/tests/ui/workflows.rs`, složení workflow nad oběma světy. Nad skutečným se `StandInClaude`, serverem v testu a stránkou, na které se objeví záznam. Běh v `fake_world` posune `skip`, krok s `fail` v nastavení selže.
- **Formulář ze schématu** a cestu zpátky na stejný JSON zkouší `crates/workflow_view/src/form/tests.rs`. Úprava rozepsaného workflow je v `crates/workflow/src/draft.rs`.
- **Volání okna** zkouší `crates/workflow/tests/workflow/local.rs`, řádky v databázi `crates/workflow/src/table/tests.rs`. Běh ve worktree je v `crates/window/tests/local.rs`, složka a nástroje agenta se skutečným Claude Code v `claude_code.rs`.

### Gramatiky

Test nic nestahuje. `LocalParts::new` gramatiky nemá, jen s `with_grammars`. Vydání nahrazuje `grammars::test_support::Server`: server na localhostu s malou gramatikou jazyka RON, kterou si test přeloží z `crates/grammars/tests/ron` přes `cc`. Umí i přerušené spojení, jiný archiv a nikoho na druhém konci. `parser.c` je vyrobený z `grammar.js` vedle (`tree-sitter generate --abi 14`).

Skutečné vydání zkusí ručně `cargo run -p grammars --example release -- <složka>`: stáhne ho a načte gramatiku každého jazyka z tabulky. Pusť ho, když se mění vydání nebo verze kitu.

### Dokument a jazykový server

`crates/document/tests/files.rs` zkouší kopie otevřených souborů bez okna: pořadí, dvě otevření jednoho souboru, sledování a pomalé uložení, které hraje roura (`mkfifo`). `crates/document/tests/real.rs` otevře nad nimi editor, jazykové servery běží jako skutečné procesy. V `properties.rs` vedle něj píše náhodný uživatel a porovnávají se texty. Jeden případ stojí tolik co dvacet jiných, proto jich je dvacetkrát méně než v ostatních `properties`. V `disk.rs` jsou uložení a změny souboru jiným programem. `disk/properties.rs` je hází v náhodném pořadí s úpravami a s koncem serverů a hlídá dvě věci: text uživatele je v editoru, na disku, nebo se ho uživatel sám vzdal, a cizí text nic nepřepíše bez jeho odpovědi. O změně na disku se dokument dozví krokem `Look`, tedy i pozdě. Skutečnou cestu od systému zkouší `the_document_hears_of_a_change_on_the_disk` a testy okna v `real.rs`. V `server.rs` je jazykový server: ten samý testovací program, spuštěný pluginem. Bere protokol doslova a text zná jen z toho, co dostal.

### Pluginy

- **Co je nainstalované, vypnuté a odebrané**, i po restartu, zkouší `crates/plugin/tests/installed.rs` nad vymyšleným repozitářem (`plugin::test_support::Repository`), tedy i instalaci, aktualizaci a odmítnutý archiv.
- **Život pluginu nad složkou** od prvního souboru po konec serverů zkouší `crates/plugin/tests/catalog.rs`.
- **Stránku Plugins** zkouší `crates/workbench/tests/ui/settings.rs`.

### Databáze

- **Nový krok tabulek** patří na konec `STEPS` v `crates/db/src/history.rs`. Testy v `db.rs` převedou databázi ze staré verze a porovnají řádky všech tabulek.
- **Skutečnou databázi** zkusí převést `cargo run --package db --example migrate -- ~/.aigent/aigent.db`. Pracuje s kopií v dočasné složce, původní soubor jen čte, a vypíše, kolik řádků která tabulka měla a má. Aigent přitom nesmí běžet.
- Po převodu starší Aigent databázi neotevře. Kdo zkouší větev s novým krokem, ať si soubor napřed zkopíruje.

## Program v TypeScriptu

Crate `claude_agent` v sobě nese přeložený program v TypeScriptu. Vyrobí ho `task sidecar:claude:build` (potřebuje Bun). Každá úloha, která překládá workspace, ho spustí před sebou, beze změny to stojí 30 ms. Program, který neodpovídá zdrojům, je chyba překladu.

Crate `terminal` potřebuje hotovou knihovnu `libghostty-vt`, tu stáhne `task ghostty` do `lib/ghostty-vt`. Oboje má každá úloha, která překládá workspace, mezi `deps`.

- **Bez změny v `sidecar/claude/` se jeho kontroly přeskočí.** Testy crate běží s testy ostatních crates.
- **Testy proti sestavenému programu a pokrytí crate** jsou až v `maintenance`: pouští podruhé testy, které už jednou prošly, jen jinak.
- **Clauda nahrazuje skript, nebo skutečný Claude Code proti API na localhostu** s falešným klíčem. Na testy tedy musí být Claude Code nainstalovaný, přihlášený ne.
- **`task sidecar:claude:phcs` se pouští ručně.** Balíček `@ph/phcs` je v lokálním registru, hooky na něm nestojí.
- **Placené jsou jen `sidecar:claude:e2e`, `sidecar:claude:chat` a `sidecar:claude:workflow`.** Pouští je uživatel, žádný hook ani agent.

Ostatní úlohy popisuje [sidecar/claude/README.md](../../sidecar/claude/README.md#testy).

## Kam patří nový test

Vždy do nejlevnější skupiny, která chybu dokáže odhalit.

- **Chování okna:** když ho jde ověřit na stavu, do `window/tests/state.rs`, jinak do `workbench/tests/ui.rs`.
- **Funkce nebo crate:** `#[test]` do `mod tests` v tom souboru. Když testů přibude na stovky řádků, patří do `tests.rs` vedle.
- **Něco má platit vždy:** `proptest!` do modulu `properties`.

Soubory `fake_world` jdou uložit jen v paměti. Jiný program v testu nahradí `write_file`, neúspěšné uložení `end_next_save`.

Test nikdy nesahá na skutečnou domovskou složku `~/.aigent`. Když ji potřebuje, dá si vlastní: `Directory::set_home` nebo proměnná `AIGENT_HOME` v podprocesu, protože se za běhu nemění. Bez vlastní dostane chybu. Zařídí to funkce `test-support` crate `paths`, kterou má mít v `[dev-dependencies]` každý crate, který `paths` používá.

Chyba se nejdřív potvrdí testem, který kvůli ní padá, a teprve pak se opraví.

## Co musí vyzkoušet člověk

Tohle žádný test neověří:

- skutečný model a skutečné ceny,
- start z Finderu a Quit z Docku, když Claude pracuje,
- nabídku macOS, oznámení a přepnutí systému mezi světlým a tmavým vzhledem,
- vzhled: obrázky z `task preview` se s ničím neporovnávají.

## Nastavení nástrojů

| Soubor | Nástroj |
| --- | --- |
| `.config/nextest.toml` | nextest, spouští testy |
| `.cargo/mutants.toml` | cargo-mutants, které soubory vynechat |
| `.config/deny.toml` | cargo-deny, známé díry a povolené licence |
| `.config/typos.toml` | typos, česky psané soubory a výjimky |
| `.config/speed.toml` | meze rychlosti pro `task speed` |
| `.rustfmt.toml` | rustfmt |
| `sidecar/claude/bunfig.toml` | Bun: formát a pokrytí TypeScriptu |
