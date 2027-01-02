# Kontroly a testy

Kontroly se dělí podle okamžiku, kdy se pouští. Každá skupina je jeden příkaz a skládá se z úloh, které jdou pustit i samostatně.

| Příkaz | Kdy | Kdo ji pouští |
| --- | --- | --- |
| `task checks:commit`, krátce `task checks` | před každým commitem, i tím, který dokončuje sloučení | git hook `pre-commit`, jediný |
| `task checks:full` | po větším celku práce, ne po každé změně | ten, kdo práci řídí |
| `task checks:build` | před vydáním | člověk, agent jen na jeho výslovný pokyn |

Chybějící nástroje doinstaluje `task repo:setup:tools`.

## Před commitem

Jen to, co jde rychle a nic nepřekládá. Zbytek ověří CI po pushi.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:fmt`, `claude_agent:fmt` | formát, rovnou ho opraví |
| `checks:lint:structure` | pravidla stavby, trvají pár sekund: nečtené exporty, kruhy mezi moduly, závislosti proti směru a kolik crates se znovu přeloží po změně každého crate (`xtask/rebuilds.txt`, číslo smí jen klesat) |
| `checks:lint:coupling` | provázanost modulů: známka nesmí být horší než dnes a kruh nesmí být žádný, trvá pár sekund |
| `claude_agent:checks:version` | změna programu v `claude_agent/` zvýšila verzi v `package.json` |
| `claude_agent:checks:ts` | typy a testy TypeScriptu, jen když se `claude_agent/` změnil |

## Na GitHubu

CI (`.github/workflows/ci.yml`) testuje každé PR do `main`, i draft, a pak `main` po sloučení. Běží na Linuxu, protože je tam rychlejší a počítačů je víc. Co platí jen na macOS, ověří až testy na počítači autora: `task checks:full`, nebo jen `task test`.

| Úloha CI | Co kontroluje |
| --- | --- |
| Plan | jen u PR: popis je plán ve správném tvaru (`.github/scripts/plan.ts`), jinak se nic dalšího nespustí |
| Lint | `task checks:static`: formát, pravidla stavby, překlepy, závislosti, licence, provázanost |
| Clippy | clippy nad celým kódem i testy, odkazy v komentářích |
| Window | testy okna (`workbench`) |
| Parts | testy ostatních crates a příklady v komentářích |
| CI | všechno předchozí prošlo. Jediný check, který vyžaduje `main` |

- **Push do větve PR:** novější commit zastaví běh nad starším.
- **Když běh spadne:** `gh run view <id> --log-failed` vypíše proč. Lokálně pusť jen testy, které spadly: `task test -- <název>`.
- **Co CI nedělá:** překlad crate `app`, který volá Objective-C, větve kódu jen pro macOS, dlouhé náhodné testy, meze rychlosti a testy protokolu a pokrytí `claude_agent`, to všechno je v `checks:full`. Pravidla `@ph/phcs` pro TypeScript jsou v registru, který je jen na počítači autora, a pouští se ručně.
- **Cache** přeložených knihoven ukládá jen `main`, větve ji čtou.
- **Testy změněných crates** pustí ručně `task test:changed`.

### Pull request do `main`

1. Práce začne větví z `main` a **draft** PR, jehož popis je plán. Draft se sám nesloučí a Claude na GitHubu ho neopravuje.
2. Každá hotová část je commit a push, CI ji otestuje.
3. Uživatel si větev vyzkouší (`task run`) a označí PR jako připravené (Ready for review).
4. Od té chvíle spadlé PR opraví Claude a zelené se samo sloučí (squash).

- **Sloučení** zapne `auto-merge.yml` u každého PR vlastníka nebo Clauda, které není draft.
- **Opravu** dělá `claude-fix.yml`. Claude dostane plán, změnu a logy a jeho opravu ještě jednou ověří samo workflow. Co smí a nesmí, je v `.github/claude-fix.md`: test změní, jen když to plán chce.
- **Kdy skončí:** po pěti opravách bez commitu autora, nebo když z plánu nepozná, co je správně. Pak se zeptá v komentáři.
- **Co platí hned a co až z `main`:** `ci.yml` se bere z PR, `auto-merge.yml`, `claude-fix.yml` a zadání Clauda vždy z `main`.
- **Identita:** všechno píše aplikace `aigent-claude` (`CI_APP_CLIENT_ID`, `CI_APP_KEY`). S `GITHUB_TOKEN` by se po pushi žádné CI nespustilo. Claude běží na předplatném (`CLAUDE_CODE_OAUTH_TOKEN`).

### Vlny mutants

`task test:mutants:wave` pustí další vlnu: GitHub schválně rozbije další kus kódu a Claude dopíše testy tam, kde si toho žádný nevšiml. Pouští ji jen uživatel, vždy po jedné.

```mermaid
flowchart LR
  T[task test:mutants:wave] --> B[větev mutants-N z main]
  B --> P[výběr souborů]
  P --> O[testy crate]
  O --> A[testy okna]
  A --> C[Claude píše testy]
  C --> R[PR do main]
  R --> M[CI a sloučení]
```

- **Velikost:** aspoň 100 mutantů z jednoho crate, vždy celé soubory. Jinak `SIZE=300`.
- **Doba:** asi hodina a čtvrt a pak CI nad PR. Změřeno na vlně 1: 142 mutantů, testy crate 15 minut, testy okna 39, Claude 19.
- **Ověření:** každý nový test musí na svém mutantovi spadnout, to zkouší workflow a ne Claude.
- **Skutečná chyba:** Claude ji potvrdí testem a opraví. PR se sloučí samo, oprava je v jeho popisu a komentář na ni upozorní. Stejně tak na otázku, kterou neuměl rozhodnout.
- **Kód změněný po vlně** se znovu nezkouší, na změněné řádky je `task test:mutants`.

| Soubor | Co v něm je |
| --- | --- |
| `.cargo/mutants-order.txt` | pořadí crates: napřed ty, kde se dá ztratit práce |
| `.cargo/mutants-examined.txt` | soubory, které už některá vlna prozkoušela |
| `.cargo/mutants.toml` | mutanty, které žádný test zachytit nemůže, každý s důvodem |

## Po větším celku

`task checks:full`: všechno, co nic nestojí. Opraví, co umí, a zbytek vypíše. U velkého plánu běží dvakrát: zhruba v polovině a na konci. Mezi tím se dlouhé náhodné testy nepouští.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:fmt`, `checks:lint:fix` | formát a podezřelý kód, obojí rovnou opraví. Pravidla z `[workspace.lints]` v kořenovém `Cargo.toml` jsou chyby a úlohu shodí: celá skupina `pedantic`, `unwrap` mimo testy, zahozený `Result`, výjimka bez důvodu, zbytečná kopie, `dbg!` a `todo!` |
| `checks:lint:structure` | nečtené exporty, kruhy mezi moduly, závislosti na vyšší vrstvě, větve podle systému a kolik crates se znovu přeloží po změně každého crate: číslo v `xtask/rebuilds.txt` smí jen klesat |
| `checks:lint:coupling` | provázanost modulů: známka nesmí být horší než dnes a kruh nesmí být žádný. Co opravit první, řekne `cargo coupling --hotspots .` |
| `checks:spell` | překlepy |
| `checks:lint:deps` | nepoužité závislosti |
| `checks:lint:licenses` | licence a zdroje závislostí a že GPUI i tracing jsou v programu jen jednou, bez sítě |
| `checks:lint:xtask` | samotný nástroj na kontrolu struktury |
| `claude_agent:checks:commit` | typy a testy TypeScriptu v `claude_agent/` s pokrytím aspoň 90 % každého souboru, lint crate `claude_agent`, kde je chyba i varování |
| `test:unit` | všechny testy: logiku funkcí a crates, celé okno nad vymyšlenými daty, i testy `properties` s méně vstupy a testy `claude_agent` |
| `test:doc` | příklady kódu v komentářích |
| `checks:doc` | odkazy v komentářích, které nikam nevedou. Web z komentářů vyrobí a otevře `task doc` |
| `test:property` | co má platit vždy, na 100 tisících náhodných vstupů, drahé testy na 5 tisících |
| `claude_agent:checks:merge` | testy protokolu proti sestavenému sidecaru, pokrytí crate `claude_agent` aspoň 97 % řádků |
| `test:speed` | časy terminálu a částí nad složkou proti mezím, viz [Meze rychlosti](#meze-rychlosti). Poslední, aby vedle měření nic nepřekládalo |

`task checks:orphans` je mimo obě skupiny a pouští se ručně jednou za čas: najde soubory `.rs`, které žádný `mod` nepřipojuje, takže se nepřekládají a jejich testy neběží. Každý crate mu trvá asi minutu.

Testy okna běží v `test:unit`, viz níže. Testy starého okna jsou v tagu `floem-final` jako seznam scénářů (`git show floem-final:crates/lapce/tests/app/tests.rs`).

### Meze rychlosti

`task test:speed` pustí dva příklady v profilu `fastdev` a selže, když je některý čas nad mezí z `.config/speed.toml`. Bez překladu trvá pod minutu. Hlídá hlavně prodlevu mezi klávesou a písmenem v terminálu.

| Příklad | Co měří |
| --- | --- |
| `workbench --example terminal` | celé okno kreslené skutečným písmem do paměti: snímek poté, co terminál vypsal desítky kB, jedno písmeno, a klávesu přes skutečný `/bin/sh` až po nakreslený snímek s jejím písmenem (300 kláves, medián a 95 %). Klávesu měří třikrát: samotnou, když se zároveň ukládá soubor 15 MB, a když sousední terminál vypisuje `yes` |
| `window --example folder_speed` | části nad skutečnou složkou bez okna: klávesa a její echo, uložení 15 MB, seznam souborů, hledání a git |

- **Co hlídá:** čas, který mezi klávesou a písmenem stráví náš kód: cesta klávesy do shellu, emulátor, stavba a kreslení okna.
- **Co nehlídá:** čekání na obnovení displeje a práci grafické karty. Okno se kreslí do paměti a hned, jak je co kreslit. Na obrazovce je prodleva delší o čekání na další snímek displeje.
- **Čísla závisí na tom, co počítač zrovna dělá.** Proto je úloha poslední v `checks:full` a ručně se pouští, když nic jiného neběží. Meze mají rezervu, zhruba dvojnásobek naměřeného.
- **Změna meze:** číslo v `.config/speed.toml` je v milisekundách a nad ním je poznámka, co bylo naměřeno. Kdo ho mění, přepíše i poznámku a v commitu napíše proč. Mez klávesy nesmí být nad 8 ms. Měření bez meze se jen vypíše, mez pro měření, které neexistuje, úlohu shodí.
- **Jen čísla** bez mezí vypíše příklad sám: `cargo run --profile fastdev -p workbench --example terminal`. S mezemi má za `--` argument `--limits .config/speed.toml`.
- **Nové měření** je volání `Limits::say(jméno, popis, časy)` v příkladu a tabulka `[příklad.jméno]` v souboru mezí. Společný kód je v `crates/window/examples/support/limits.rs`.

Kolik snímků okno nakreslí mezi klávesou a písmenem hlídá v CI test `a_key_draws_one_frame_and_the_letter_is_in_it`. Že výstup terminálu nestaví znovu sidebar, střed ani thread, hlídá `the_output_of_a_terminal_builds_only_its_screen`.

Sloučení jde stejnou branou: `task repo:setup` nastaví `main` tak, že se `git merge` zastaví před commitem a dokončí ho `git commit`.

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

**Náhodný uživatel** je v `ui/chance.rs`: nad `fake_world` klikne na cokoli nakresleného, pustí nabízený příkaz, zmáčkne klávesu, píše, čeká, odpoví na otázku, změní velikost okna, a jiný program mu mění soubory. Po každém kroku okno kreslí, v deníku není jiná chyba než ty z `EXPECTED` a žádný neuložený text nezmizel bez otázky. Na konci je okno v klidu. Krok se vybírá z toho, co jde zrovna udělat (`possible`), nový druh kroku patří tam. Když projde méně, vypíše test nejkratší cestu slovy. V CI jdou 4 cesty, v `test:property` o tisícinu `CASES`: sto cest trvá asi 8 minut.

**Dlouhé cesty** přes víc částí jsou v `ui/journeys.rs`: od prvního startu po commit, oprava chyby z terminálu, dva workspaces, worktree, projekt, workflow nad stránkou projektu, hledání, nastavení, profily Clauda, plugin, konec a nový start, a co selže. Všechno se dělá klikáním a psaním a běží nad stejnými částmi jako aplikace (`Computer`), jen bez gramatik ze sítě. Čeká se přes `until`. Pole, jehož text drží někdo jiný (nastavení), piš přes `write_as_the_system`: `write` kreslí dřív, než se o změně kdokoli dozví, a starý text by se vrátil.

**Změny v gitu** jsou v `ui/changes.rs`. Každý test tam běží dvakrát, nad `fake_world` a nad skutečným repozitářem, trait `World` říká, co je na nich jiné. Kdo ve skutečném repozitáři commituje, musí vypnout nastavení gitu uživatele (`World::start` pro `LocalParts`): `GIT_CONFIG_GLOBAL` platí jen pro program `git`, `git2` potřebuje i `set_search_path`. Koš je v testech složka `trash` v domovské složce, do skutečného se nic nedává.

**Terminály** jsou v `ui/terminals.rs`, co dělá emulátor s klávesami, myší, odkazy a obrázky, zkouší testy uvnitř `crates/terminal/src/emulator.rs` a `frame.rs`. Nad `fake_world` hraje shell `FakeShell`: odpovídá na klávesy, `print` do něj vypíše cokoli, `take_written` vrátí, co okno poslalo, a `sleep` v něm běží, dokud nepřijde `ctrl-c`. Emulátor má vlastní vlákno a skutečné hodiny: `draw` a ostatní pomocníci na něj počkají (`Terminal::settle`), po vlastním `cx.run_until_parked` zavolej `test.settle_terminals`. Co je na obrazovce, řekne `Terminal::frame`. Skutečný je `/bin/sh` a zkouší ho hlavně `crates/terminal/tests/local.rs`. Domovskou složku má dočasnou a historii vypnutou, shell uživatele test nikdy nespustí: `LocalParts::new` bez `with_programs` terminály ani úlohy nenabízí. Odpověď shellu pozdrží `hold` a pustí `release`: bez toho odpoví dřív, než to kterýkoli skutečný program stihne, a snímek nakreslený před odpovědí by test neviděl. Klávesu bez snímků okolo pošle `key`, `press` kreslí celé okno před ní i po ní. Rychlost kreslení a kláves změří `cargo run --profile fastdev -p workbench --example terminal`, její meze hlídá `task test:speed`.

**Jazyky a editor** jsou v `ui/real/languages.rs`: barvy, pravidla úprav, hledání, klávesy editoru a velké soubory.

Skutečné části složené bez okna, tedy worktrees, běhy a threads nad opravdovým repozitářem, zkouší `crates/window/tests/local.rs`. Každá část sama má testy ve svém crate.

### Threads s Claudem

Nic z toho nestojí peníze a nic nečte ani nemění rozhovory uživatele: `CLAUDE_CONFIG_DIR` je vždy v dočasné složce.

- **Clauda hraje `StandInClaude`** (`claude_agent/src/testing.ts`), sidecar i SDK jsou skutečné. První slovo zprávy říká, co udělá: `echo`, `write` (píše, dokud ho nikdo nezastaví), `use NÁSTROJ JSON` (ptá se na povolení), `ask [JSON…]` (zeptá se na všechno naráz, s čímkoli, co dotaz může mít, a odpoví rozhodnutími), `form` (formulář MCP serveru), `crash`. Co nabízí za modely, říká proměnná `STAND_IN_ABOUT`, model `refused` odmítne. Program a záznam jeho startů dělá `StandIn`, takže test pozná i to, že se Claude nespustil.
- **Uložené rozhovory** zapíše `Conversations` ve formátu Claude Code. Náhrada sama nic neukládá, takže thread přežije restart jen s konceptem nebo frontou.
- **Kam test patří:** pravidla threadů do `crates/thread/tests/threads.rs`, ovládání Clauda (volby, dotazy, fronta) do `threads/controls.rs`, profily do `threads/profiles.rs`, co je v databázi do `crates/thread/src/table/tests.rs`, cesta do okna do `crates/workbench/tests/ui/claude.rs`. `LocalParts::new` bez `with_claude` threads nenabízí, ostatní testy se tak Clauda netýkají.
- **Skutečný Claude Code proti vymyšlenému API** je v `crates/thread/tests/claude_code.rs`: soubory rozhovorů, jména, archiv, povolení, pokračování, plán, volby, příkazy a zpráva poslaná hned. Claude Code musí být nainstalovaný, přihlášený ne.
- **Rychlost** seznamu stovek rozhovorů a rozhovoru o desítkách MB změří `cargo run --profile fastdev -p thread --example thread_speed`.
- **Rychlost** hledání (seznam souborů, první výsledek, konec, sto tisíc jmen) změří `cargo run --profile fastdev -p search --example search_speed [-- složka]`.
- **Rychlost** částí nad složkou (klávesa v terminálu, i když se ukládá velký soubor, git, seznam souborů, hledání, paměť a vlákna v klidu) změří `cargo run --profile fastdev -p window --example folder_speed [-- repozitář]`. Pracuje v kopii. Její meze hlídá `task test:speed`.

### Stránky

- **Dotazy šablon** jsou v `crates/record/tests/queries.rs`. Nový způsob, jak přes ně něco změnit nebo přečíst něco soukromého, patří do seznamů v `nothing_can_be_changed` a `what_is_private_cannot_be_read`.
- **Šablony** zkouší `crates/page/tests/pages.rs` nad skutečnou databází: stránka jako data, Markdown pro agenta, skrývání a řádek chyby. Příklad z [pages.md](pages.md) je jeden z testů, takže změna dokumentu mění i jeho.
- **Co se pamatuje a co se po změně řekne**, zkouší `crates/page/tests/library.rs` nad odpověďmi, které počítají dotazy.
- **Soubory, události a výchozí stránky** zkouší `crates/page/tests/local.rs`, nástroje Clauda `crates/thread/tests/pages.rs` se `StandInClaude`: `tool read_page {"page":"prices.mdx"}` zavolá nástroj a odpoví jeho výsledkem.
- **Okno** zkouší `crates/workbench/tests/ui/pages.rs`, sdílené testy nad oběma světy. V `fake_world` je zápis šablony `write_template` a záznamů `write_records`. Druh, do kterého nikdo nic nezapsal, je pro dotaz chyba.
- **View** zkouší `crates/page_view/tests/page_view.rs` nad vymyšlenými daty, bez databáze. Obrázek stránky nakreslí `cargo run --profile checks -p page_view --example page_preview`.
- **Rychlost** nad sto tisíci záznamy změří `cargo run --release -p page --example page_speed [-- počet záznamů]`.

### Workflows

- **Kroky, kontrola a `fetch`** zkouší `crates/workflow/tests/workflow.rs` nad skutečnou databází. Clauda hraje `StandInClaude`: `json {…}` na prvním řádku instrukcí je výstup kroku, `hold on` čeká na zastavení. Server je v testu.
- **Pořadí kroků, souběh a zámky** jsou v `crates/workflow/src/engine/tests.rs` s brickem, který poslouchá test.
- **Nová chyba, kterou má říct kontrola**, je řádek tabulky v `tests/workflow/check.rs`, nové porovnání schémat v `shape.rs`.
- **Příklady z [workflows.md](workflows.md)** jsou test, změna dokumentu mění i jeho.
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

Crate `claude_agent` v sobě nese přeložený program v TypeScriptu. Vyrobí ho `task claude_agent:build` (potřebuje Bun): napřed pustí typy a testy TypeScriptu. Každá úloha, která překládá workspace, ho spustí před sebou, beze změny to stojí 30 ms. Program, který neodpovídá zdrojům, je chyba překladu.

Crate `terminal` potřebuje hotovou knihovnu `libghostty-vt`, tu stáhne `task ghostty:library` do `lib/ghostty-vt`. Obojí spouští úloha `prepare`, kterou má každá úloha překládající workspace mezi `deps`.

- **Bez změny v `claude_agent/` se jeho kontroly přeskočí.** Testy crate běží v `test:unit` s ostatními crates, tedy po každé změně v Rustu. Přidají k nim asi 7 s.
- **Co běží před commitem, určil čas** (Apple M3, bez překladu): typy pod 1 s a testy TypeScriptu 11 s. Testy proti sestavenému programu 12 s a pokrytí crate 15 až 22 s jsou až v `checks:full`, pouští podruhé testy, které už jednou prošly, jen jinak.
- **Clauda nahrazuje skript, nebo skutečný Claude Code proti API na localhostu** s falešným klíčem. Na testy tedy musí být Claude Code nainstalovaný, přihlášený ne.
- **`task claude_agent:phcs` se pouští ručně.** Balíček `@ph/phcs` je v lokálním registru, hooky na něm nestojí.
- **Placené jsou jen `claude_agent:e2e`, `claude_agent:chat` a `claude_agent:workflow`.** Pouští je uživatel, žádný hook ani agent.

Ostatní úlohy popisuje [claude_agent/README.md](../claude_agent/README.md#testy).

## Před vydáním

Obojí předchozí a k tomu:

| Úloha | Co kontroluje | Proč není dřív |
| --- | --- | --- |
| `checks:audit` | bezpečnostní díry závislostí | mění se i bez naší změny |
| `test:coverage` | které řádky žádný test nespustí | je to přehled ke čtení, sám nic neshodí |
| `test:miri` | chyby paměti v `unsafe` kódu | je asi stokrát pomalejší |
| `test:mutants` | samotné testy: rozbije změněné řádky a hlásí ty, u kterých žádný test nespadl | trvá i přes půl hodiny |

Mutace berou řádky změněné od `BASE`, tedy od posledního vydání: `task checks:build BASE=<commit nebo tag>`. Celou aplikaci zkouší po kusech [vlny mutants](#vlny-mutants). TypeScript v `claude_agent/` rozbíjí `task claude_agent:mutants`, na desítky minut a jen ručně.

## Kam patří nový test

Vždy do nejlevnější skupiny, která chybu dokáže odhalit.

- **Chování okna:** když ho jde ověřit na stavu, do `window/tests/state.rs`, jinak do `workbench/tests/ui.rs`.
- **Funkce nebo crate:** `#[test]` do `mod tests` v tom souboru. Když testů přibude na stovky řádků, patří do `tests.rs` vedle.
- **Něco má platit vždy:** `proptest!` do modulu `properties`.

Soubory `fake_world` jdou uložit jen v paměti. Jiný program v testu nahradí `write_file`, neúspěšné uložení `end_next_save`.

Test nikdy nesahá na skutečnou domovskou složku `~/.aigent`. Když ji potřebuje, dá si vlastní: `Directory::set_home` nebo proměnná `AIGENT_HOME` v podprocesu, protože se za běhu nemění. Bez vlastní dostane chybu. Zařídí to funkce `test-support` crate `paths`, kterou má mít v `[dev-dependencies]` každý crate, který `paths` používá.

Chyba se nejdřív potvrdí testem, který kvůli ní padá, a teprve pak se opraví.

## Nastavení nástrojů

| Soubor | Nástroj |
| --- | --- |
| `.config/nextest.toml` | nextest, spouští testy |
| `.cargo/mutants.toml` | cargo-mutants, které soubory vynechat |
| `.config/deny.toml` | cargo-deny, známé díry a povolené licence |
| `.config/bacon.toml` | bacon, úlohy pro `task checks:watch` |
| `.config/typos.toml` | typos, česky psané soubory a výjimky |
| `.config/speed.toml` | meze rychlosti pro `task test:speed` |
| `.rustfmt.toml` | rustfmt |
| `claude_agent/bunfig.toml` | Bun: formát a pokrytí TypeScriptu |
