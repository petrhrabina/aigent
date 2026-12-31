# Rozhodnutí

Co bylo při přestavbě Lapce na Aigent rozhodnuto bez uživatele, a proč. Co rozhodl uživatel, je v `CLAUDE.md` a v [plan.md](plan.md).

## Licence a převzatý obsah

- **Ze Zedu se nekopíruje kód.** Jeho crates jsou GPL, Lapce je Apache 2.0. Výjimka má volnou licenci: barvy tématu One (MIT). Do fáze 1 v repozitáři nejsou, vrátí se s motivem v podobě pro gpui-kit.
- **Diagramy Mermaid kreslí `merman`.** Některé jeho nepřímé závislosti jsou pod MPL 2.0. Ta platí po souborech a na náš kód se nerozšiřuje.
- **Lapce je v okně About mezi zdroji.** Jeho weby, Discord a Matrix tam nejsou, patří původnímu projektu.

## Crates

- **Názvy crates jsou bez předpony.** Konfigurace je `settings`, klávesy `keypress`. Typy `Lapce…` zůstávají, aby šly přebírat změny z původního projektu.
- **Co je `pub`, hlídá `cargo xtask lint` podle jmen.** Přesná analýza přes `rust-analyzer` trvá přes čtyři minuty, porovnání jmen tři sekundy. Něco přehlédne, ale nic si nevymyslí: všech 456 nálezů šlo zneveřejnit a projekt se přeložil.
- **`xtask` je samostatný workspace**, aby ho překlad aplikace a její testy nepřekládaly.

- **Terminál řídí knihovna Ghostty (`libghostty-vt`).** Uživatel ji vyzkoušel v samostatném okně a schválil, `alacritty_terminal` a zkušební crate `ghostty` zmizely. Knihovna umí jen terminál, okno a kreslení jsou naše. Její rozhraní v C je od 1.0 stabilní, obálka pro Rust ještě ne, proto je na pevném commitu. Knihovna se stahuje hotová od autorů a ověřuje se její otisk. Zamítnuto: překlad ze zdrojů, protože potřebuje Zig, a celé `libghostty` i s kreslením, protože nemá stabilní rozhraní a kreslí do vlastního okna macOS, přes které by okno GPUI nic nenakreslilo.
- **Terminály nejdou přes proxy.** `LocalShells` spouští programy rovnou přes `pty`. Zavření složky v proxy je proto neukončí, při odebrání worktree je zavírá okno (`WindowState::leave`).
- **`pty` stojí na `portable-pty`** a má tři vlákna na terminál: čtení, zápis a čekání na konec. Zapisovač `portable-pty` při svém zániku pošle konec řádku, tedy by spustil rozepsaný příkaz, proto zaniká až po konci programu. Zapnuté mazání celých znaků UTF-8 (`IUTF8`) knihovna nemá, nastavuje se po otevření. Program, který jde spustit, ale jeho interpret chybí, ohlásí chybu až v terminálu, `portable-pty` ji nevrátí.
- **Okno je v prostoru Display P3** a barvy do něj převádí jen terminál. Ostatní barvy vypadají stejně, GPUI jejich čísla kreslí bez převodu tak i tak.
- **Terminál se programům hlásí jako `ghostty`** (`TERM_PROGRAM`), aby poznaly, co umí. `TERM` je `xterm-ghostty` jen s nainstalovanou aplikací, jinak by ho systém neznal. Integrace se shellem se z ní jen čte, je pod GPL.
- **Dvojklik určuje systém**, ne emulátor: počet kliknutí z události se mu předá.
- **Nastavení `line-height` terminálu zůstalo**, jeho odebrání by ze starých souborů udělalo chybu. Rámečky a bloky se kreslí a nepíšou, takže spolu sousedí i s větší výškou.

## Crates podle částí aplikace

Crates byly dělené podle vrstvy: `domain` (typy a trait `Backend` s 84 metodami) četlo 21 crates a stav
všeho v `app_state` 13, takže změna jedné části překládala všechno. Pravidla jsou v
[architecture.md](architecture.md), mapa v [crates.md](crates.md).

- **Část má v jednom crate typy, pravidla, trait pro přístup ven, stav i chybu.** Zamítnuto: jeden crate se stavem všeho (`project` v Zedu), společný typ chyby a společný výčet událostí.
- **Co okno nenabízí, je `None` ve `window::Parts`.** Výčet `Feature` a chyba `NotOffered` zmizely, na chybějící část se nejde zeptat omylem.
- **Zbytek stavu je crate `window`, ne modul ve `workbench`**, jak chtěla mapa. Čtou ho views a `workbench` stojí nad nimi, takže by vznikl kruh. Drží záložky, cestu zpět, otázky před zavřením a spojuje části.
- **Skutečné části skládá `window::LocalParts`, vymyšlené `fake_world`.** Obojí vrací stejné `Parts`. `fake_world` je vlastní crate, protože ho čtou testy `window`, `workbench` i `task preview` a nese data cizích projektů. Falešná implementace jedné části (`FakeShell`) je u ní za `test-support`.
- **`transcript` je vlastní crate, ne součást `thread`.** Stejné položky čte i `workflow` u kroku s agentem a `thread` na `workflow` nezávisí.
- **`root` a `keeper` stojí pod částmi.** Proxy složky sdílí `git`, `search`, `explorer`, `document`, `lsp` i `terminal` a skončit smí, až ho nikdo nepotřebuje. `root` zanikne s `proxy`.
- **Úpravy více souborů od jazykového serveru dělá `document`**, `lsp` je jen přinese. Zná neuložené texty, `lsp` ne.
- **Tabulky v databázi patří částem** (`<část>/src/table.rs`), `db` drží jen spojení, vlákno pro zápis a pořadí migrací. Které stránky změna ovlivní, říká `record` podle svých schémat.
- **Rozbité rozložení okna je varování, ne chyba:** okno se otevře s výchozím a nic se neztratilo. Databáze, kterou nejde přečíst, je chyba.
- **`ui` nezná žádnou část kromě hledání a nastavení.** Ikona threadu je v `thread_view`, stav běhu ve `workflow_view`. Přehledy si je odtud berou, zamítnuto bylo nechat je v `ui`, záviselo by zase na všem.
- **Log volání má cíl `aigent::call`** a jméno části v poli `part`, dřív `aigent::backend`.

## Vzhled a chování starého okna

To, co popisují tyhle body, je jen v tagu `floem-final`. Zůstávají tu jako poučení pro nové okno.

- **Agent má vlastní sloupec** mezi levými panely a středem, na celou výšku. Terminál je jen pod středem. Agent proto není mezi panely (`PanelKind`), nejde přesunout, a má vlastní `Focus::Agent`.
- **Agent se spustí, až uživatel klikne do zprávy**, ne když je sloupec vidět. Jinak by běžel v každém otevřeném okně. Zobrazení sloupce tlačítkem ho nespustí, maximalizace ano, protože zprávu zaměří.
- **V úzkém okně ustupuje Agent.** Střed má nejméně 300, Agent 280, boční panely 150. Nejdřív se zužuje Agent, pak pravé a levé panely. Když to nestačí, Agent se skryje a po zaměření zprávy zakryje střed.
- **Maximalizace Agenta končí, jakmile uživatel použije střed**, a neukládá se. Jinak by se soubor otevřel pod Agentem a psalo by se do neviditelného editoru.
- **Starší uložené rozložení se jednou nahradí výchozím.** Pozná se podle čísla verze (`LAYOUT_VERSION`). Otevřené soubory, breakpointy a sbalené sekce zůstanou.
- **Nové okno má 1280×800** místo 800×600, aby se do něj výchozí sloupce vešly. Uložená velikost okna platí dál.
- **Panel Agent mluví jen protokolem bridge.** Agent s ACP je schovaný za adaptérem (`agent_ui/src/acp_backend.rs`), takže se smaže bez zásahu do panelu. Kdo agenta spouští, určí `agent.backend`; bez něj bridge, když je nastavený.
- **Odpověď vlastními slovy se na otázku agenta píše do zprávy**, karta nemá vlastní pole. Zpráva by stejně během otázky odejít nemohla. Povolení i odpovědi jde vybrat číslicí, dokud je zpráva prázdná.
- **Uložené vlákno se načte bez spuštění Clauda**, ten se pustí až s první zprávou (`agent/load` se `start: false`).
- **Poslední vlákno se po startu jen nabídne**, načte se po kliknutí do zprávy nebo tlačítkem. Bridge, který `start: false` nezná, by jinak pustil Clauda v každém okně.
- **Volby modelu, effortu a režimu se mezi vlákny nepamatují.** Výchozí hodnoty má každý účet ve svém profilu, jako ve forku Zedu. Pamatuje se jen účet zvolený naposled.
- **Zprávu Agent neodešle, když se před ní nepodaří nastavit zvolený režim nebo model.** Jinak by běžela s jinými právy, než uživatel chtěl.
- **Zmínka `@soubor` je obyčejný text zprávy.** Na odkaz pro agenta se změní až při odeslání, a jen když soubor existuje. `@types/node` tak zůstane textem a koncept jde uložit bez dalších dat.
- **Fronta zpráv po chybě nebo zrušení čeká na uživatele.** Další zpráva by jinak navázala na něco, co se nestalo. Po restartu čeká taky.
- **Obrázky v konceptu se neukládají**, jen text a fronta.
- **Velký obrázek se zmenší místo odmítnutí.** Model ho stejně vidí zmenšený.
- **Obrázek ze schránky čte `arboard`**, protože schránka ve Floemu umí jen text.
- **Kvóta se nezjišťuje, dokud neběží agent**, protože by ho dotaz spustil.
- **Nepoužité nové vlákno se při přepnutí zavře**, aby po něm nezůstal běžet proces.
- **Panel Workflows je v přepínači, dokud bridge neřekne, že workflow nenabízí.** Zjistit to předem by znamenalo spustit bridge v každém okně. Spustí ho až první zobrazení panelu.
- **Workflows se ptají jen před tím, co stojí peníze, něco zastaví, zapíše ven nebo nejde vrátit.** Příprava, archivace běhu a synchronizace boardu běží na jeden klik.
- **Model a úsilí běhu jsou v panelu Workflows napevno.** Protokol je neposílá, jejich hodnoty jsou v `docs/bridge-protocol.md`.
- **Agent se při ukončení aplikace jen požádá o konec.** Aplikace na něj nečeká.
- **Při přepisování starší zprávy fronta čeká.** Rozepsaný text a obrázky se odloží a potom vrátí, fronta pokračuje až po odpovědi na novou zprávu.
- **Projects nahradily Open Editors.** Sekce, její kód i nastavení `open-editors-visible` jsou pryč, otevřené soubory ukazují záložky. Starý klíč v nastavení se ignoruje.
- **Projekt, který běží, má záložku okna.** Klik na projekt ji ukáže nebo založí. Záložky už uměly držet soubory, terminály a agenty na pozadí, takže nevznikl druhý způsob, jak mít víc projektů.
- **Po startu běží jen projekt, který byl vidět.** Ostatní jsou v seznamu a spustí se kliknutím, i s otevřenými soubory. Dvacet projektů by jinak spustilo dvacet proxy.
- **Open Folder už nenahradí projekt v záložce**, otevře další. Dřív by bez ptaní ukončil běžící agenty.
- **Zavření záložky a odebrání projektu se ptá, jen když v něm agent pracuje nebo čeká.**
- **Vlákna všech projektů vypisuje jeden bridge.** Kvůli tomu se bridge spustí hned po startu, Claude ne.
- **Řádky a záložky se stavem nepulzují**, mají jen barvu a znak. Trvalá animace by pořád překreslovala okno.
- **Systémové oznámení chybí.** Aigent zatím žádné posílat neumí.
- **`.app` se podepisuje ad hoc**, tedy bez certifikátu. Pro vydání se zadá `CODESIGN_IDENTITY`.
- **Stránka z palety dostane vlastní záložku, klik v panelu Pages přepíše stránku v té přední.** Panel se prochází jako web, jinak by po chvíli bylo záložek jako stránek.
- **Akce na stránce smí volat jen `workflow/` a `docs/`.** Stránka je obsah a nesmí se dostat k agentovi.
- **Ikony stránek se mapují na nejbližší, které Aigent má.** Sada Lucide by se musela přibalit kvůli pár obrázkům.

## Postup

- **Větve se slučují lokálně, GitHub se nepoužívá.** Čekání na něj zdržovalo. Kontroly pouští git hooky: `checks:commit` před commitem a `checks:merge` před sloučením do `main`.
- **Windows ani Linux se nepodporují.** Uživatel je nepoužívá. Větve podle systému, které v kódu zbyly, jsou v `xtask/baseline.txt`.

## Model dokumentu podle Zedu

Jak tyhle potíže řeší Zed a co z toho máme my. Zed má licenci GPL: je přečtený, popsaný vlastními slovy a nic z něj není převzaté. Kdo staví dál, vystačí s touhle tabulkou.

| Otázka | Zed a proč | My |
| --- | --- | --- |
| Kdy je soubor neuložený | Porovná verzi textu s verzí při posledním uložení. Příznak by po vrácení všech změn zůstal viset. Soubor jen pro čtení neuložený být nemůže, nový nebo smazaný jen s nějakým textem | Stejně, ale porovná se text: návrat zpět u nás dá textu nové číslo revize. |
| Kdy je konflikt s diskem | Disk má jiný čas než při uložení a zároveň jsou v editoru neuložené úpravy. Smazaný soubor konflikt není | Místo času otisk obsahu (`DocumentOrigin`), proxy ho porovná těsně před zápisem. Čas se změní i bez změny obsahu, třeba přepnutím větve tam a zpět |
| Soubor se změnil na disku | Bez neuložených úprav se sám načte znovu, s nimi se na něj nesáhne a uživatel se rozhodne | Stejně |
| Načtení znovu | Na pozadí spočítá rozdíl a použije ho jako obyčejnou úpravu, jen když se text mezitím nezměnil. Zůstane historie i kurzor | Stejně: `replace_ranges`, nikdy `set_value`, ten historii smaže a o změně neřekne |
| Co se uloží | Snímek textu s verzí. Po zápisu je uložená právě ta verze, ne to, co uživatel mezitím dopsal | Stejně, číslem je revize |
| Jak se soubor zapisuje | Přímo do něj, ne přes dočasný soubor a přejmenování. To by rozbilo odkazy, práva a sledování. Atomicky píše jen vlastní nastavení | Taky přímo, ale vedle leží kopie, dokud zápis neuspěje. Pád v půlce tedy práci nevezme. Uměla to už crate `buffer` |
| Kdo dokument vlastní | Editory. Sklad na ně jen ukazuje, dvě otevření naráz sdílí jedno načtení. S posledním editorem dokument zanikne a server dostane `didClose` | `WindowState` drží `Entity<Document>`, zahození zavře i kopii v proxy. Soubor má jednu záložku, takže není co sdílet |
| Jak rozsahy drží na místě | Kotva patří ke vloženému kousku textu, ne k číslu. Kit kotvy pro cizí data nemá | Rozsahy v bajtech posune každá úprava. Text připsaný těsně před nebo za rozsah do něj nepatří, rozsah s celým smazaným textem zanikne |
| Číslo verze a servery | Pro každý server zvlášť si pamatuje poslední snímky s čísly. Odpověď umístí do snímku, o kterém mluví, a posune ji na dnešní text. Neznámé číslo zahodí | Číslo je jedno pro všechny, protože změny posílá proxy všem ve stejném pořadí. Dokument si pamatuje posledních 500 změn. Neznámé číslo zahodí, novější odpověď je na cestě |
| Diagnostika z `cargo check` | Mluví o souboru na disku, i když ji pošle server s číslem dnešního textu. Posouvá se od uložené verze | Stejně, podle zdroje `rustc` a `clippy`. Bez toho se s každou zprávou serveru vracela na místo ze začátku |
| Konce řádků | V paměti má jen `\n`, pamatuje si jeden druh konce pro celý soubor a při uložení tak sjednotí i smíšený | Editor, proxy i disk mají bajty přesně stejné. Kit ani proxy je nemění, převod by byl jen další místo, kde se kopie rozejdou. Enter v kitu ale vždy vloží `\n`: u souboru, který byl celý v CRLF, to srovná uložení, smíšený soubor zůstane, jak je |

## Přepis na gpui-kit

Zadání je v [plan.md](plan.md). Tady je, co při něm rozhodl orchestrátor.

- **Bránu do `main` tvoří hook `pre-merge-commit`.** Sloučení vždy dělá vlastní commit (`--no-ff`) a hook nad sloučeným kódem pustí `checks:verify` a `checks:merge`. Plán navrhoval úlohu `task merge` a hook `reference-transaction` se značkou ověřeného commitu. Hook už existoval, je jednodušší a nikdo na něj nemusí pamatovat. Zamítnuto i proto, že značky by se musely uklízet.
- **`git commit` přímo do `main` brána nezastaví**, projde jen `checks:commit`. Přepis proto jde vždy přes větve `rewrite/…`.
- **Směr závislostí hlídá pravidlo `crate-direction` v `cargo xtask lint`**, ne test. `xtask` už závislosti crates zná, test by je četl podruhé. Místo tabulky vrstev se směr čte ze jména: `*_view` kreslí, `ui`, `sidebar`, `overview`, `workbench` a `app` jsou okno, zbytek jsou části. Nový crate tak nepotřebuje řádek v tabulce.
- **Motivy a ikony zmizely ze `settings` celé**, i s volbami `color-theme` a `icon-theme`, načítáním motivů z pluginů, schématy a výchozími soubory. Barvy a ikony dá gpui-kit (R24). Vlastní typ pro barvu proto nebyl potřeba. Zamítnuto: převést je na vlastní typ a nechat bez čtenáře.
- **Ze `settings` zmizely volby starého okna:** `ui.icon-size`, `ui.header-height`, `ui.status-height`, `ui.tab-separator-height`, `ui.scroll-width`, `ui.palette-width`, `ui.tab-close-button`, `editor.show-tab` a `editor.show-markdown-preview`. Ostatní volby editoru a terminálu zůstaly, fáze 11 je projde proti tomu, co umí kit.
- **`settings` nezávisí na `proxy` ani na `language`.** Proxy potřebovalo jen kvůli motivům z pluginů, `language` jen jako cestu k `paths`. Změna v jazycích ho tak nepřekládá.
- **Staré cesty přes `proxy::plugin`, `proxy::terminal` a `language::buffer` zmizely.** Držely se kvůli starému oknu. Kdo crate potřebuje, jmenuje ho přímo.
- **V `icons/` zůstaly ikony souborů, složek a symbolů.** Ostatní má kit (Lucide). Ikony podle typu souboru tu nikdy nebyly, dodávaly je jen motivy z pluginů.
- **Úlohy `run`, `build`, `release` a `errors` zmizely, `mac:*` zůstaly a řeknou, že není co sestavit.** První tři jsou jeden řádek a vrátí je fáze 1 s binárkou, deník chyb má PoC vlastní. Podpis a balení na macOS by se psaly znovu, proto zůstaly.
- **`checks:merge` tvoří licence závislostí, příklady v komentářích a náhodné vstupy.** Licence jsou tu kvůli balíčkům, které přinese gpui-kit, a trvají vteřinu. `test:miri` zůstalo v `checks:build`: skoro minutu zkouší jeden crate, který se nemění.
- **Test na náhodných vstupech má teď `encoding`.** Všechny dosavadní patřily odstraněným crates (`keypress`, `markdown`) a `test:property` by neměla co pustit. Převod pozic mezi UTF-8 a UTF-16 je místo, na kterém stojí spojení editoru s jazykovými servery. Porovnávání snímků (`insta`) zmizelo s posledním snímkem.
- **Složka aplikace je jedna pro všechny druhy sestavení.** Názvy podle vydání (`Aigent-Debug`, `Aigent-Nightly`) a funkce `portable` zmizely. Kdo chce ladit bokem, nastaví `AIGENT_HOME`. Zamítnuto: přípona podle druhu sestavení, odporuje R17 a `AIGENT_HOME` umí totéž.
- **Cesty z `paths` vrací `io::Result`, ne `Option`.** Neznámá domovská složka i složka, kterou nejde vytvořit, je chyba s důvodem a řekne ji volající. Zamítnuto: zapsat chybu do logu přímo v `paths`, protože log sám leží v domovské složce a při startu ještě neběží.
- **Domovská složka se určí při prvním použití a do konce procesu se nemění.** Pozdější `set_home` skončí chybou, jinak by část souborů zůstala jinde. Relativní `AIGENT_HOME` se počítá od složky, ve které proces běží.
- **V `paths` zůstaly jen cesty, které něco čte:** nastavení, pluginy, gramatiky a dotazy. Mezipaměť, deník chyb v dočasné složce a socket v rozložení domovské složky nejsou. `logs/` a `themes/` přidá fáze, která je začne číst, každá je jeden řádek. Zamítnuto: nechat je v `xtask/unread.txt`.
- **Test bez vlastní domovské složky dostane chybu, ne `~/.aigent`.** Zařídí to funkce `test-support` crate `paths` v `[dev-dependencies]`. Dřív testy proxy zakládaly složku pluginů ve skutečných datech uživatele. Zamítnuto: nastavit `AIGENT_HOME` v nextestu, neplatilo by to pro `cargo test` a spouštění z editoru.
- **Úlohy sidecaru jsou v `claude_agent/Taskfile.yml` a z kořene se volají jako `claude_agent:*`.** Program v TypeScriptu patří k sobě i se svými úlohami. Každá úloha Aigentu, která překládá workspace, má `prepare` mezi `deps`, a ta ho sestaví a beze změny ji to stojí 30 ms. Zamítnuto: sestavení přímo v `build.rs`, protože by spouštělo Bun a instalaci balíčků i z editoru.
- **Bez hotového sidecaru se workspace nepřeloží a jen na macOS s Apple Silicon.** Crate jinde neběží. `task mac:binary UNIVERSAL=true` proto přestane jít, jakmile ji bude používat aplikace. Zamítnuto: prázdná náhrada pro ostatní systémy, kterou by nikdo nespustil.
- **Commit pouští typy a testy TypeScriptu a přísnější lint crate, sloučení testy proti sestavenému sidecaru a pokrytí crate.** Rozhodl čas: první skupina trvá asi 15 s, druhá asi 30 s a pouští podruhé testy, které už jednou prošly. Obě se přeskočí, když se v `claude_agent/` nic nezměnilo.
- **Testy crate zůstaly v `test:unit` a běží po každé změně v Rustu**, i když se `claude_agent/` nezměnil. Stojí to asi 7 s. Zamítnuto: vyřadit je a pouštět zvlášť, pak by `test:unit` neříkala pravdu o celém workspace.
- **`@ph/phcs` zůstal mezi závislostmi sidecaru, i když ho hook nepouští.** Instalace registr nepotřebuje, dokud je balíček v cache Bunu, a to platí i pro nový worktree. Když se cache smaže, musí Verdaccio jednou běžet. Zamítnuto: vyndat ho z `package.json`, protože ho potřebuje `eslint.config.ts` a s ním i kontrola typů.
- **Rust v `crates/claude_agent` má formát Aigentu (85 znaků na řádek)**, TypeScript svůj (`claude_agent/bunfig.toml`). Zamítnuto: vlastní `.rustfmt.toml`, jeden repozitář by měl dva formáty Rustu.
- **Pravidlo `unused-export` platí i pro `claude-agent`, bez výjimky a bez řádků v `unread.txt`.** Její testy a příklady čtou celé veřejné API a pravidlo je počítá jako čtenáře. Zamítnuto: seznam knihoven, které pravidlo přeskočí, protože by neměl co skrývat.
- **Lint crate zůstal přísnější než jinde (`missing_docs`, `pedantic`, varování je chyba).** Hlídá ho `claude_agent:checks:clippy`, protože `checks:lint:fix` varování jen vypíše.
- **Vlastní úloha crate na mutace zmizela, stačí `test:mutants`.** cargo-mutants bere do kopie i `claude_agent/dist` a `node_modules`, takže testy crate v ní projdou. `claude_agent:mutants` zbyla pro TypeScript.
- **S crate se zvedly sdílené závislosti v `Cargo.lock`:** `zstd-sys` 2.0.1 → 2.2.1 (smí být jen jedna, `zstd` 0.11 ji sdílí s 0.14), `tempfile` 3.10 → 3.27, `dyn-clone` a `pkg-config`. Ostatní zůstaly.
- **`tracing` je z crates.io, ne z gitu.** Verzi z gitu (0.2) nic nepotřebovalo a s GPUI (0.1) by v programu byly dvě, každá s vlastním odběratelem, takže by se logy backendu ztratily. Že se všechny sejdou v deníku, hlídá test `diagnostics/tests/sources.rs`, a že `tracing` ani GPUI nejsou v programu dvakrát, hlídá cargo-deny v `checks:lint:licenses`. Zamítnuto: převodník mezi oběma verzemi.
- **Z `language` zbyla tabulka jazyků a načítání gramatik, už teď a ne až ve fázi 2.** Kit potřebuje tree-sitter 0.27, `language` měla 0.22 a cargo dovolí v programu jen jednu, protože je v ní knihovna v C. Zvýraznění (`syntax/`), `lens.rs` a `style.rs` nic nečetlo a plán je stejně nahrazuje kitem (R5, A.3), proto zmizely, i s kódem pod MPL a s údaji pro minimapu a přilepené hlavičky v tabulce. Kód je v tagu `floem-final`. Zamítnuto: převést ho na 0.27, znamenalo by to přepsat iterátory a časové limity kódu, který nemá čtenáře.
- **Gramatiku dá `LapceLanguage::grammar()`** jako `tree_sitter::Language` a texty dotazů, tedy to, co chce registrace jazyka v kitu (P3). Ručně ověřeno: 108 stažených gramatik se v tree-sitteru 0.27 načte a jejich dotazy na barvy se přeloží.
- **`parking_lot` je aspoň 0.12.5.** GPUI volá funkci, kterou starší verze nemá, a samo si o ni neřekne.
- **`app` má knihovnu a binárka jen volá `app::run`.** `xtask` čte u každého crate knihovnu a start aplikace v ní jde testovat.
- **Logy jsou v `~/.aigent/logs`**, i z `task run`. Proměnná `ADE_LOG_DIR` z PoC zmizela, stejné umí `AIGENT_HOME`. Verzi a commit v deníku dává `meta`, ne čtení `.git` za běhu, to ve worktree nefungovalo.
- **Seznam našich crates pro log hlídá test.** V PoC v něm dva chyběly a jejich ladicí hlášky se tiše ztrácely.
- **`workflows` z PoC je soukromý modul `simulation` v `fake_world`**, nic jiného ho nečte.
- **`xtask` nečte složku `data` v crate.** `fake_world` tam má zdrojáky cizích projektů a jména v nich by zakryla nečtené exporty.
- **`task build` jen překládá a `task run` si překlad udělá samo.** Kontroly mají vlastní úlohy. `task release` nevznikla, stejné dělá `mac:binary`.
- **Testy okna běží v `test:unit`, tedy už před commitem.** Je jich 17 a se 16 testy stavu přidají k běhu asi 3 s. Plán je chtěl aspoň před sloučením. Zamítnuto: vlastní úloha v `checks:merge`, chyba by se ukázala později.
- **Obrázky z `task preview` jsou v `target/preview`**, kde git nic nesleduje a kam patří ostatní výstupy.
- **Každé čtení ze `store` si otevře vlastní spojení jen pro čtení.** Stojí to asi 0,1 ms a nečeká na zápis ani na jiné čtení. Zamítnuto: zásoba spojení, dokud čtení nebudou stovky za vteřinu.
- **Každý zápis je jedna transakce a jde přes `Store::write`.** Až bude potřeba dát o změně vědět ostatním, patří to tam.
- **Zahození posledního `Store` počká, až vlákno zavře databázi.** Soubor je pak celý a jde hned otevřít nebo zkopírovat. Zamítnuto: nechat vlákno doběhnout samo, konec by nešlo poznat.
- **Migrace běží s vypnutými cizími klíči a každý krok pak zkontroluje, že žádný záznam neukazuje nikam.** SQLite neumí změnit každý sloupec, tabulka se někdy musí založit znovu, a se zapnutými klíči by to smazalo vše, co na ni ukazuje.
- **Složka workspace se ukládá jako úplná cesta v UTF-8 bez koncového lomítka.** Jinak by jedna složka šla přidat dvakrát. Odkazy a velikost písmen `store` neřeší, skutečnou cestu mu dá volající. Zamítnuto: číst v `store` disk, workspace může být i na odpojeném.
- **Sloupce `icon` a `settings` u workspace jsou v tabulce, ale API je zatím nemá.** Nic je nečte ani nemění, přidá je fáze, která je bude potřebovat.
- **P9 vyšel: test okna nad skutečným proxy počká sám na odpovědi a na události přes `wait_for` z kitu.** Volání backendu je synchronní a GPUI ho v testu pouští na vlákně testu, takže `run_until_parked` skončí, až když proxy odpoví. Událost přijde z cizího vlákna a GPUI takovou v testu odmítne, dokud se nezavolá `allow_parking`. Potom běží skutečný čas a `TestAppContextExt::wait_for` kreslí okno, dokud podmínka neplatí. 40 opakování za sebou při dvojnásobném vytížení procesoru prošlo. Zamítnuto: počítadlo rozdělané práce v obalu, je nulové i ve chvíli, kdy systém změnu souboru ještě neohlásil, a bylo by to kód aplikace kvůli testu (dřívější `PendingWork`).
- **Volání proxy čeká na odpověď na vlákně, které si ho vyžádalo, a nevrací `Task`.** Plán chtěl `request → Task`. Metody traitů částí jsou ale synchronní a entita části je volá na pozadí. Čeká se nejdéle 30 s, pak je to chyba. Že vlákno proxy spadlo nebo skončilo, pozná volání hned: vlákno drží konec kanálu, který se s ním zavře.
- **Po pádu proxy selže jedno volání a další založí nový.** Jinak by se složka dala otevřít až po restartu aplikace.
- **Událost říká jen, co se změnilo, ne na co.** `FilesChanged` a `GitChanged` nesou složku. `WindowState` znovu načte slot, když nad tou složkou nástroje pracují, strom souborů se načte podle čísla `files_version`, až když je vidět. Změna uvnitř souboru událost nemá, otevřený soubor řeší fáze 2.
- **Co proxy neví, je `None`:** co je připravené ke commitu, počty řádků jednotlivých souborů a větev složky bez repozitáře. Přejmenovaný soubor je smazaný a přidaný, tak ho má i git bez hledání přejmenování.
- **Na první stav gitu se čeká.** Proxy o složce bez repozitáře mlčí, proto se `git` nejdřív zeptá `git2`, jestli v nějakém je. Zamítnuto: vrátit do té doby stav beze změn, nebyla by to pravda.
- **Strom vynechává `.git`, `.svn`, `.hg`, `CVS`, `.DS_Store` a `Thumbs.db`**, výchozí hodnotu nastavení `files-exclude`. Nastavení začne platit ve fázi 11.
- **Soubor nad 16 MB a soubor, který není text v UTF-8, se odmítne** (`Refused`, tedy varování, ne chyba). Skutečnou mez editoru změří P8. Proxy kvůli tomu dostal vlastní kód chyby `RpcError::NOT_TEXT`, chování se nezměnilo. Zamítnuto: poznat důvod podle textu chyby.
- **Test nad skutečnými vlákny zachytí logy celého procesu** (`diagnostics::capture_all_threads`). `capture` vidí jen vlákno testu, chyba z proxy by v něm chyběla.
- **Co z okna přežije restart, je jeden záznam `layout`**: místo okna, otevřený panel, sbalený sidebar, spodní panel, rozměry a poslední workspace. Chybějící pole má výchozí hodnotu, rozbitý záznam se zapíše do logu a platí výchozí celý. Zamítnuto: klíč na každou hodnotu, při změně okna by se psalo víckrát.
- **Panel threadu se po startu neotevírá**, pamatuje se jen jeho šířka. Bez vybraného threadu by byl prázdný, vybraný thread vrátí fáze 3.
- **Šířka sidebaru se neukládá, protože je pevná.** Plán její změnu nejmenuje.
- **Místo okna drží UUID obrazovky**, její číslo se po restartu systému mění a souřadnice okna GPUI počítá od ní. Když obrazovka chybí nebo by z horního okraje okna nebylo vidět aspoň 100 × 20 bodů, okno se otevře uprostřed.
- **`Workspace::missing` říká, že složka není na disku.** Workspace v seznamu zůstane, přehled to řekne a nabídne podívat se znovu nebo ho odebrat. Nástroje nad složkou se do té doby nenabízejí, jinak by každý start zapsal stejné chyby.
- **Odebrání workspace se ptá jen na to, co by se ztratilo:** na neuložené soubory a na threads, kde Claude pracuje. Jinak se neztratí nic, složka zůstane na disku a jde přidat znovu, oznámení to řekne. S projekty (fáze 7) se otázka musí zvážit znovu.
- **Složka se přidá pod svou skutečnou cestou** (`canonicalize`), takže odkaz ani jiná velikost písmen nevytvoří druhý workspace.
- **Seznam se přeřazuje po jednom místě**, z přepínače i z palety. Zamítnuto: tažení, nabídka kitu ho neumí.
- **`cmd-p` otevře do fáze 8 paletu příkazů**, protože soubory ještě hledat nejde. Dotaz bez předpony a s předponou, kterou backend neumí, ukáže seznam režimů. Zamítnuto: prázdný režim souborů a klávesa, která nic neudělá.
- **Příkaz, který zrovna nemá co dělat, není v paletě** (zpět bez historie, zavřít záložku bez souboru). Rozhoduje o tom stejná funkce jako o klávesách.
- **Ze status baru zmizelo napevno napsané `LF`**, u souboru s CRLF lhalo.
- **Databáze se otevírá na pozadí a okno na ni čeká** (asi 25 ms), aby se rovnou otevřelo na svém místě. Zamítnuto: otevřít okno hned a pak ho přesunout.
- **Když start selže, řekne to malé okno `Aigent cannot start`** s důvodem a cestou k logu, i když nejde založit ani log. Návratový kód zmizel, GPUI na macOS proces ukončí samo.
- **Prostředí shellu se čte až po startu na pozadí**: `$SHELL -l -c`, tedy jako dřív jen přihlašovací shell a jen když Aigent nespustil terminál. Dřív na něj start čekal a bez časového limitu. Na tomhle počítači trvá 10 ms (celé i s převzetím do 100 ms), interaktivní shell 340 ms a dal stejnou `PATH`. Výstup profilu se oddělí značkou a proměnné nulovým bajtem, po 10 s se shell ukončí. Kdo bude spouštět programy (fáze 3, 6 a 9), musí na načtení počkat.
- **První panika v běhu ukáže systémové oznámení přes `osascript`**, tedy z jiného procesu, který pád přežije. Podrobnosti má deník, vlastní soubory `crash-*.log` se nevrátily. Zamítnuto: volat CoreFoundation přímo, bylo by to `unsafe` kvůli jednomu dialogu.
- **Obsluha paniky v `rayon` se nevrátila.** Naše crates ho už nepoužívají a GPUI přes něj nepouští úlohy, které by proces shodily.
- **Start nad vymyšlenými daty zanikl i s funkcí `mock`.** Vzhled ukáže `task preview`. Kdyby fáze potřebovala vymyšlený svět ovládat rukou, je to příklad o deseti řádcích.
- **P5, polovina v `claude-agent`, vyšel: krok jde pustit se schématem, které je známé až za běhu.** `Claude::run_with_schema` vezme JSON Schema jako hodnotu a vrátí `Answer<Value>`, s `run::<T>` sdílí celou cestu. Ověřeno skutečným Claude Code 2.1.358 proti napodobenému API, placeně ne. Kontrola spojení kroků přijde s crate `workflow`. Zamítnuto: jedna funkce pro obojí, typ i schéma by šly zadat naráz.
- **Výstup hlídá Claude Code i my.** Claude Code dá schéma modelu jako vstup nástroje `StructuredOutput`, výstup zkontroluje a po pěti špatných pokusech krok skončí chybou. Nekontroluje ale formáty (`date`, `uri`), jen je pošle modelu. Naše kontrola je přidá a nezávisí na verzi Claude Code, která je v počítači. Výstup se špatným formátem je chyba, i když už stál peníze. Zamítnuto: spolehnout se na Claude Code, do záznamů by se dostalo datum, které datem není.
- **Schéma se zkontroluje dřív, než se Claude spustí** (`Error::Schema` s místem a důvodem). Claude Code většinu rozbitých schémat odmítne také a zadarmo, ale schéma s jiným kořenem než `"type": "object"` přijme, i když výstup je vždy objekt: krok pak platí za pokusy, které nemůžou vyjít. Zamítnuto: nechat to na něm.
- **`$schema` se před odesláním odebere.** Claude Code zná jen draft 7 a schéma, které se hlásí k jinému, odmítne, i kdyby z něj nic nepoužilo. Co z novějšího draftu nezná (`prefixItems`), odmítne samo jako neznámé klíčové slovo, takže se nic nepřečte jinak potichu. Naše kontrola čte schéma podle draftu, který uvádí, bez něj podle 2020-12. Zamítnuto: dovolit jen draft 7, běžné soubory uvádějí 2020-12.
- **Schéma pro krok musí být celé v jedné hodnotě.** `$ref` do jiného souboru se odmítne, z disku ani ze sítě se nic nečte. Kdo bude číst `~/.aigent/schema` (fáze 10), sdílené typy napřed vloží do `$defs`: umí to `jsonschema::bundle` a Claude Code takový tvar přijal. Vlastní klíčová slova (`x-…`) ve schématu být nesmí. Zamítnuto: číst soubory v `claude-agent`, složku aplikace nemá znát.
- **Schémata kontroluje crate `jsonschema`** (MIT) bez výchozích funkcí, tedy bez HTTP, TLS a čtení souborů. Přidá do programu 16 malých crates a zvedne `ahash` na 0.8.17. Zapíná `float_roundtrip` v `serde_json` pro celý program: desetinná čísla se čtou přesně, o něco pomaleji. Jeho `borrow-or-share` má licenci MIT-0, tedy MIT bez povinnosti uvést autora, a `deny.toml` ji povoluje jen jemu. Zamítnuto: vlastní kontrola a `ajv` v sidecaru, ten je dočasný.
- **P1 vyšel: kopie textu v proxy drží s editorem kitu.** Zpráva `Update` s `RopeDelta` a revizí zůstala, záložní cesta z přílohy D není potřeba. Náhodné úpravy (víc kurzorů, vracení, schránka, skládaná písmena, smíšené konce řádků) nad skutečným editorem a skutečným proxy zkouší `crates/document/tests/real/properties.rs`. Diagnostiku skriptovaného serveru `server.rs` vedle, skutečný `rust-analyzer` je vyzkoušený ručně.
- **Pravdu má jen text editoru, dokument o ní proxy vypráví přes `DocumentCopy`.** Její volání nečekají a chodí z vlákna UI jedním kanálem, takže úpravy nejde přeházet. Ostatní metody částí běží na pozadí a pořadí nezaručí. Zamítnuto: číslovat úpravy a v proxy je řadit, a posílat celý text.
- **Jedna událost editoru je jedna revize**, i když má víc úprav (víc kurzorů, vrácení). Proxy přijme jen revizi o jedna větší a stejnou délku textu. Jinak nezmění nic, serverům nic neřekne a jednou požádá o celý text. **Ztrátu poslední úpravy pozná až další úprava nebo uložení**, proto uložení odmítnuté kvůli revizi znamená poslat text znovu a zkusit to ještě jednou.
- **Úpravy z kitu se před odesláním porovnají s texty.** Po mrtvé klávese kit hlásí výměnu celého dokumentu. Dokument z ní vezme jen to, co se opravdu liší, jinak by po každém `ě` zmizela diagnostika a serveru by šel celý text. Skládané písmeno se neposílá, dokud není napsané.
- **Když proxy spadne, dokument si kopii otevře znovu** a pošle jí svůj text i původ (`comes_from`). Pozdější uložení tak nepřepíše, co mezitím zapsal jiný program.
- **Diagnostika chodí po jednotlivých serverech** (`PublishDiagnostics` nese server). Sloučený seznam míchal zprávy o různých verzích textu.
- **Pozice v UTF-16 se převádí na dvou místech:** odpovědi v `document` (`offset_at`), úpravy pro servery v `plugin_host` (`document_change.rs`), obojí přes `encoding`. Osamělé `\r` je podle protokolu konec řádku, podle kitu ne. Server proto u takového souboru dostává celý text a diagnostika v něm může být o řádky vedle.
- **Pluginy běží, ale jazykový server až pro otevřený dokument.** Otevření složky přečte jen popisy nainstalovaných pluginů. Vypínač `set_plugins_disabled` zanikl. Plugin s jazykem spustí jen dokument v tom jazyce. `workspace-contains` se hledá ve složce jen pro pluginy bez jazyka, a jen jednou. Dřív kvůli tomu proxy při startu prošel celou složku.
- **`Copies::text` nahradilo `open_document`.** Soubor, který nejde přečíst, je chyba. Dřív proxy vrátil prázdný text a uložení by soubor smazalo.
- **Soubor ve sledované složce nemá vlastní sledování.** macOS při každé změně seznamu zastaví hlášení všech ostatních a vlákno proxy asi na 0,1 s, tolik stálo každé otevření souboru.
- **Server, který naběhne pozdě, dostane text z katalogu pluginů**, ne z proxy. Dřív se ho ptal proxy a změny, které už čekaly ve frontě, pak dostal dvakrát.
- **Při práci běží jen nejnutnější kontroly, všechny až na konci fáze** (rozhodl uživatel 29. 12. 2026). Před commitem formát a překlad, před sloučením testy, `task checks:phase` se vším ostatním jednou za fázi. Dřív trval commit minuty a sloučení 2 až 10 minut. Cena: nález clippy, pravidel struktury nebo licencí se ukáže až při uzávěrce fáze a opraví se tam. Testy před sloučením zůstaly, protože dvě větve, které samy projdou, spolu projít nemusí.
- **P7 vyšel: přepis stojí na `TextView` a `MessageScroller` z kitu.** Každá položka má vlastní view a kreslí se jen to, co je vidět. S 500 položkami (304 kB odpovědí s kódem a tabulkami) trvá snímek celého okna 3,3 ms, z toho samo okno 2 ms, krok streamu 4,4 ms a otevření 7 ms. První otevření trvá 50 až 90 ms, jednou se při něm načte gramatika jazyka (Rust 30 ms). Změřeno příkladem `transcript` v profilu `fastdev` bez práce grafické karty; při plně vytíženém počítači byl krok streamu kolem 10 až 20 ms. Zamítnuto: vlastní view nad parserem kitu z přílohy D, není potřeba.
- **Cena snímku roste s délkou odpovědi, která je vidět**, protože `TextView` bez vlastního posuvu rozvrhne vždy celý text. 12 kB stojí 2 ms navíc. Kdyby vadily odpovědi o stovkách kB, je potřeba dělit je na víc položek.
- **Id položky dává Claude:** zpráva uživatele má své `uuid`, text a úvaha id zprávy z API a pořadí, nástroj své `tool_use_id`. Živý i uložený rozhovor tak dá stejné položky a views drží stav i po novém načtení. Zamítnuto: pořadí v rozhovoru, posunulo by se.
- **Uložený rozhovor nezná cenu ani délku tahu**, Claude Code je do něj nezapisuje. Konec tahu se pak neukáže. Také chybu API pozná jen podle modelu `<synthetic>` a položky subagenta se musí načíst zvlášť (`read_subagent`).
- **Neznámý druh zprávy se zapíše do logu jednou jako varování** a rozhovor jde dál. Druhy, které známe a schválně neukazujeme, se nezapisují.
- **Backend hlásí změnu rozhovoru událostí `ThreadChanged` tak často, jak chce, sbírá ji `WindowState`** po 30 ms a jen pro otevřený thread. Když se změnily jen položky, pošle `TranscriptChanged` místo `notify`, takže se zbytek okna nedozví nic. Zamítnuto: sbírat v backendu, každý by to musel umět znovu, a posílat rozdíly, položky jsou `Arc` a porovnat 500 ukazatelů nic nestojí.
- **Co uživatel otevře, zůstane na místě a roste dolů**, i na konci rozhovoru. Konec se zase sleduje, jakmile je vidět. Jinak by otevření dlouhého výstupu odsunulo jeho vlastní hlavičku.
- **Výstup nástroje se zkrátí na 40 řádků**, u příkazu na posledních 40, řádek na 1 000 znaků. Celý se otevře v editoru kitu, který kreslí jen viditelné řádky. Zamítnuto: celý výstup v `TextView`, kreslil by i neviditelné.
- **Diagramy a vzorce jsou pluginy `TextView` v crate `thread_view`** a kreslí se na pozadí, diagramy po jednom. Obrázek je pro stejný zdroj a barvy jen jeden. Diagram je do uzavření bloku kód; když nejde nakreslit, zůstane zdroj a pod ním důvod. Vzorec, který nejde vysázet, zůstane jako zdroj. Do vlastního crate půjdou, až je bude číst i fáze 5. Široký diagram se posouvá, zmenšený by nešel číst.
- **`$5 a pak $10` není vzorec**, i když ho za něj parser kitu má. Platí pravidlo Pandocu: uvnitř nesmí být mezera na kraji a za posledním `$` číslice.
- **Syntaxe `TextView` pro chat stačí (A.22).** Doplněno: upozornění `> [!NOTE]`, vzorce, Mermaid a neznámé značky (`Vec<String>` kit vynechal). Chybí a chatu nevadí: `details` se nesbalí a je celé vidět, `{#id}` u nadpisu se ukáže jako text, u kódu se neukáže soubor ani zvýrazněné řádky (`rust [src/main.rs] {1}`), číslovaný seznam uvnitř úkolu nemá čísla. Stránky ve fázi 5 je potřebují. Chybí i tlačítko na zkopírování kódu, kit na něj má `code_block_actions`.
- **Kurzor v poli přestane po 10 s nečinnosti blikat** (`CursorBlink::with_idle_timeout`). Pole pro zprávu má po otevření threadu fokus a kvůli kurzoru se dvakrát za vteřinu kreslilo celé okno.
- **Dokument se drží pro každou záložku od prvního ukázání do jejího zavření.** Na neviditelném nic neběží, jen jeho jazykový server. Zamítnuto: držet jen vybraný, jeho text a historie by se přepnutím ztratily.
- **Uložení a čtení z disku jdou stejnou frontou jako úpravy** (`DocumentCopy::save`, `read_disk`). Otázka se odešle hned z vlákna UI, na odpověď se čeká na pozadí. Zamítnuto: metoda traitu na pozadí, písmeno napsané hned po `cmd-s` by ji předběhlo a uložení by odmítla revize.
- **Událost o změně souboru nenese text, dokument si ho přečte sám.** Text v události mohl být starší než naše uložení, které ho mezitím přepsalo, a dokument by ho načetl zpátky. Zamítnuto: porovnávat časy.
- **Co smí uložení přepsat, říká jen původ textu** (`comes_from`). „Nechat moje“ znamená, že text ode dneška pochází z cizího souboru, a další uložení ho přepíše. Když se soubor změní znovu, uložení se zase odmítne. Zamítnuto: příznak „přepiš cokoli“.
- **Potíž s diskem je pruh nad textem s tlačítky, ne dialog** (Overwrite, Load from Disk, Keep Mine). Odmítnuté uložení k němu přidá oznámení. Pruh nic nezastaví a platí stejně pro jeden soubor i pro dvacet po přepnutí větve.
- **Smazaný soubor s textem se při zavření ptá, i když v něm nic neuloženého není**, protože jeho text už jinde není. `cmd-alt-s` ho ale sám nevrátí, po přepnutí větve by vyrobil soubory, které v ní nemají být.
- **Uložení ukončí skládání písmene a uloží ho tak, jak je vidět.** Zamítnuto: uložit bez něj, zavření přes „Save“ by ho ztratilo.
- **Konce řádků CRLF se srovnají při uložení**, jako jeden krok vrácení. Zamítnuto: u úpravy, každý Enter by měl krok navíc a jeho vrácení by se hned zase opravilo.
- **Načtení z disku se počítá po řádcích** (crate `similar`, kterou má i kit), takže kurzor mezi dvěma změnami i místo na obrazovce zůstanou. Zamítnuto: jeden rozdíl od první do poslední změny.
- **Neuložené se hlídá i ve stavu okna.** Workspace, jehož složka zmizí nebo se vrátí, si záložky nechá. Dřív by je nový seznam workspaces zavřel.
- **Na konec aplikace se ptá i Quit v Docku a odhlášení.** GPUI 0.3 na to nemá místo: jeho delegát aplikace nemá metodu `applicationShouldTerminate:`, a systém proto aplikaci hned ukončí. `app/src/quit.rs` ji do třídy přidá za běhu přes `objc2`, je to 30 řádků s `unsafe`. Až ji GPUI bude mít, zmizí. Zamítnuto: fork GPUI, a nechat to být, byla by to nejběžnější cesta ke ztrátě práce.
- **Okno se zavře, až doběhne rozdělané uložení**, jinak by konec procesu uťal zápis v půlce.
- **Záloha neuložených textů není.** Po pádu nebo násilném ukončení je neuložené pryč.
- **Po zavření palety se focus vrátí tam, kde byl**, třeba do editoru, a klik na záložku ho dá editoru.
- **P2 vyšel: `claude-agent` funguje s úlohami GPUI a typy jeho zpráv na chat stačí.** Zpráva, stream, povolení, odmítnutí, zastavení, pád a nový start běží oknem (`crates/workbench/tests/ui/claude.rs`, Clauda hraje náhrada). Skutečný Claude Code 2.1.358 proti vymyšlenému API zkouší `crates/thread/tests/claude_code.rs`. S placeným Claudem to vyzkouší uživatel. Volání čekají na vlákně na pozadí, na zprávy každé otevřené session čeká vlastní vlákno. Zamítnuto: async v `Backend`, o Claudovi by musela vědět i `domain`.
- **Id threadu je id rozhovoru v Claude Code.** Nový thread si ho určí sám a Claudovi ho předá (`sessionId`), takže se nikdy nemění a tabulka převodů není. Nepoužitý nový thread se vrátí znovu, místo aby se hromadily.
- **Threads nabízí jen `LocalParts::with_claude`.** Bez něj by každý test okna četl `~/.claude` toho, kdo ho pouští.
- **Jeden proces sidecaru pro účet, session pro každý otevřený thread.** Start čeká na prostředí přihlašovacího shellu, nejdéle 10 s. Po pádu se spustí znovu při další potřebě. Seznam a historie sidecar potřebují, Claude Code ne.
- **Session se otevře s panelem a zavře, když ji nikdo nevidí a nic nedělá:** nepoužitá hned, použitá po 5 minutách. Tak dlouho žije cache v API, proces drží stovky MB a nový start trvá asi 0,5 s. Pracující, čekající a ta s úlohou na pozadí se nezavře nikdy. Thread obnovený po startu Clauda nespustí, udělá to až první písmeno. Zamítnuto: nechat vše běžet, a zavírat hned, přepínání mezi dvěma threads by pokaždé čekalo.
- **Stav threadu se skládá ze zpráv a nese ho událost `ThreadListed`** i s threadem a předchozím stavem. Dotazování po 2 s zmizelo i pro `fake_world`. Zamítnuto: jen říct „seznam se změnil“, čtení stovek rozhovorů po každé zprávě stojí desítky ms.
- **Text zprávy se neztratí:** než Claude začne odpovídat, je zpráva uložená jako koncept. Když skončí dřív, vrátí se do pole (`MessageReturned`). Rozepsaný text se ukládá po 0,5 s a při konci aplikace.
- **Povolení se odpovídá podle id dotazu.** Klik na starou kartu tak nepovolí jiný příkaz. Režim nastavuje aplikace (ptá se na úpravy i příkazy), i když má uživatel v nastavení Claude Code jiný.
- **Zastavení, které Claude do 5 s neposlechne, zavře session.** Stop musí fungovat vždy.
- **Řádek v `thread_meta` je jen tam, kde má co říct**, a přežije odebrání workspace: `workspace` je pak prázdné a po novém přidání složky se najde podle `cwd`. Rozhovory patří Claudovi, Aigent je nemaže.
- **Seznam se nestránkuje a rozhovor se čte celý.** 503 rozhovorů trvá 70 ms (poprvé 205 ms se startem sidecaru), rozhovor s 36 MB 250 ms, podruhé nic. Měřeno na vytíženém počítači.
- **Text zprávy ani jméno threadu nejsou v logu**, jméno bývá první zpráva. Dřív log text zprávy obsahoval.
- **Panel, který se zavře s kurzorem v poli, focus vrátí oknu**, jinak by po něm nefungovala žádná klávesa.
- **Záložku ve status baru má jen 20 naposledy použitých threads**, otevřený a ty, o kterých má uživatel vědět (pracují, čekají, selhaly, nepřečtené). Ostatní najde tlačítko „+N“ v paletě. S 500 záložkami trval snímek 300 ms místo 13 ms (neoptimalizovaný překlad). Zamítnuto: kreslit jen viditelné záložky, ve stovkách by stejně nikdo nehledal.
- **P3 vyšel: stažené gramatiky jdou do kitu za běhu.** Vydání `v0.4.5+1f9f9dd` z `lapce/tree-sitter-grammars` má 200 knihoven (ABI 13 a 14) a tree-sitter 0.27 načte všechny. Z tabulky má barvy 117 ze 122 jazyků: 18 z gramatik přeložených v kitu a 99 ze stažených. Bez barev jsou Fluent, Haxe, QL, RCL a WIT, ty vydání nemá. Ověřeno na Vue (vložený TypeScript a SCSS) a Kotlinu, které kit přeložené nemá, a na všech ostatních načtením.
- **Jména barev z dotazů Helixu se překládají na jména kitu** (`grammars/src/query.rs`). Bez toho by neměly barvu třeba čísla (`constant.numeric`), nadpisy a vlastnosti. Překlad přidává předponu (`number.constant.numeric`), protože dvě jména v jednom vzoru nesmí splynout. Operátory, závorky a proměnné nechává bez barvy výchozí motiv kitu, náš One Dark je barví.
- **Vložený jazyk, který nemáme v tabulce, se z dotazu vyškrtne.** Většina dotazů vkládá do komentářů gramatiku pro slova TODO a FIXME. Stálo by to čas při každém otevření.
- **Přeložené v kitu jsou jen jazyky, ve kterých uživatel pracuje, a `diff` s `jsdoc`**, které jsou malé a vkládají se jinam. Gramatiky přidají binárce asi 24 MB, víc než polovinu z toho SQL (13,5 MB). To zůstalo kvůli SQL v řetězcích TypeScriptu. Zamítnuto: přeložit všechny, které kit umí. C#, Kotlin, Scala, Swift, C++ a Ruby by přidaly dalších asi 19 MB.
- **Vydání gramatik je v kódu připnuté i s otisky SHA-256.** Stará aplikace brala nejnovější přes API GitHubu a nekontrolovala nic. Knihovna je kód, který běží v našem procesu: rozbalí se jen archiv, se kterým se tahle verze zkoušela. Nekontroluje se, co v knihovně je, podpis autora nemá, a při dalším načtení se otisk znovu nepočítá.
- **Stahuje se celé vydání naráz**, 17 MB, po rozbalení 154 MB, až když ho potřebuje první soubor. Trvá to asi 4 s, soubor je mezitím otevřený bez barev. Rozbaluje se do dočasné složky a jméno dostane nakonec, takže přerušené stahování nic nenechá. Zamítnuto: stahovat po jazycích, vydání to neumí.
- **Po neúspěšném stažení se další soubor zeptá znovu nejdřív za 5 minut** a uživateli se to řekne jednou.
- **Kit překládá dotaz na barvy při každém otevření souboru na vlákně UI.** U většiny jazyků do 60 ms, u C# 270 ms, Verilogu 200 ms a Kotlinu 120 ms. Mezipaměť má kit jen pro vložené jazyky a zvenku se to obejít nedá. Zamítnuto: vlastní `InputHighlighter`, přišli bychom o parsování na pozadí. Patří to nahlásit kitu.
- **Tabulka jazyků je jen v `language`**, přepsaná: 58 ze 129 řádků nemělo příponu ani jméno souboru a některé komentáře byly špatně (C# měl `#`). Kit dostane jazyk s prvním souborem. Komentáře si kit drží ve vlastní tabulce, pro jazyky mimo ni je dělá `document/src/comments.rs`. Shodu obou hlídá test, který projde všechny jazyky.
- **Odsazení určí soubor, teprve prázdný tabulka.** Hlasují řádky, které jsou hlouběji než předchozí.
- **P8: editor kitu zvládne i 100 MB, mez dávají barvy a hledání.** Optimalizovaný překlad, celé okno bez grafické karty, čas na vlákně okna:

  | Soubor | Písmeno | Vrácení | Posun | Hledání | Barvy na pozadí po úpravě |
  | --- | --- | --- | --- | --- | --- |
  | 200 tisíc řádků, 3,8 MB | 2,5 ms | 2,5 ms | 1,8 ms | 3 ms | 0,25 s |
  | 20 MB bez barev | 2 ms | 2 ms | 1 ms | 9 ms | – |
  | řádek 1 MB s barvami | 7 ms | 7 ms | 1 ms | 1 ms, první 17 ms | 0,02 s |
  | řádek 10 MB bez barev | 8 ms | 9 ms | 1 ms | 3 ms, první 160 ms | – |

  Na počítači, který zároveň překládal (zátěž 40 až 65 na 8 jádrech), to bylo asi čtyřikrát pomalejší: 20 MB s barvami 29 ms na písmeno a 5 s barvení, 50 MB bez barev 16 ms a 100 MB 34 ms, hledání ve 100 MB 143 ms. Otevření 20 MB trvá 60 ms, 50 MB 140 ms.
- **Meze velkých souborů: nad 5 MB bez barev, nad 50 MB jen ke čtení, nad 100 MB se soubor neotevře.** Platí pro vytížený počítač, protože na něm běží agenti: do 5 MB jsou barvy do vteřiny a do 50 MB je písmeno v dalším snímku. Důvod je v pruhu nad textem. Měří se text, který se přečetl, ne to, co uživatel připsal. Zamítnuto: jen jedna mez z plánu, v souboru 20 MB se psát dá.
- **V souboru nad 5 MB první písmeno napsané do editoru hledání zavře.** Kit jinak při každém stisku projde celý text. `cmd-f` pokračuje se stejnými slovy a nahrazování v panelu se to netýká. Zamítnuto: vlastní hledání na pozadí s vlastním panelem.
- **Konce řádků se při uložení srovnají i v souboru s LF**, třeba po vložení textu s CRLF. Stavový řádek tak říká pravdu. Soubor, který má obojí, se nechá být, dokud uživatel jeden nevybere.
- **Jazyk i konce řádků se vybírají v nabídce stavového řádku.** Zvolený jazyk platí do zavření záložky.
- **Skok na řádek je režim palety s předponou `+`** (`ctrl-g`, `120` nebo `120:8`). Dvojtečka z VS Code tu patří workspaces.
- **Klávesy editoru jsou ze staré aplikace.** `alt-nahoru` a `alt-dolů` posouvají řádek a berou je přepínání nápovědy k parametrům, tu fáze 9 naváže jinam. Sbalování klávesy nemělo, dostalo ty z VS Code. `cmd-l`, `cmd-u` a `cmd-enter` chybí, kit pro ně nemá akci.
- **Po otevření dalšího souboru zůstane focus v editoru.** Než se soubor načetl, starý editor zmizel a psaní šlo do prázdna. Focus teď drží místo, kde se načítá.
- **Modely a efforty říká Claude Code při startu**, náš kód nezná jediné jméno. Poslední známý seznam je v `ui_state` pod klíčem `claude`, ukazuje se do dalšího startu. Režimy povolení Claude Code nevypisuje, proto jsou výčet v `thread`. Zamítnuto: pevný seznam modelů, zastaral by s každým vydáním.
- **Volby threadu jsou v `thread_meta.options`**, model a effort platí i pro další nový thread. **Režim ne, nový thread se vždy ptá:** volnost, kterou uživatel dal jedné práci, nemá potichu platit pro jinou.
- **Volba platí, až ji Claude přijme.** Běžící session se to řekne hned, i uprostřed odpovědi, a když odmítne, nic se nezmění a okno řekne proč. Model, který už není v nabídce, nahradí výchozí a thread to napíše. Zamítnuto: nechat ho být, selhala by až první zpráva.
- **Režim, který přeskočí všechny otázky, se nenabízí** (`bypassPermissions`). Claude Code ho bez přepínače pro nebezpečný start stejně odmítne a celou session by musel spustit s ním. Auto se nabízí jen u modelu, který ho umí.
- **Volný režim je vidět pořád:** pole pro zprávu má okraj v barvě varování a tlačítko režimu ikonu. Volný je každý, ve kterém Claude mění soubory nebo pouští příkazy bez otázky.
- **Když režim změní Claude, okno ho následuje a zapamatuje si ho.** Výjimka je režim z „Always“, ten skončí s jeho session, jak to karta slíbila.
- **„Always“ pošle všechno, co Claude Code navrhl, a karta to celé vypíše** i s místem, kam se to zapíše. Neznámý návrh ukáže tak, jak přišel. Zamítnuto: vybírat z návrhů, pravidla skládá Claude Code a část z nich nemusí stačit.
- **Z více dotazů naráz je vidět nejstarší a počet ostatních**, u subagenta i jeho úkol. Další dotaz má vlastní kartu, rozepsaný důvod nebo odpověď tak nemůže odejít jinam.
- **Klávesy dotazu jsou `cmd-y` (ano), `shift-cmd-y` (vždy) a `alt-cmd-y` (ne)** a fungují i s kurzorem ve zprávě. U otázek `cmd-y` jen přejde na volby, dál vybírají číslice. Dotaz, u kterého Claude Code radí opatrnost (`defaultToNo`), klávesou povolit nejde. Zamítnuto: Enter a holá písmena, povolení by šlo dát omylem při psaní.
- **Otázky jsou formulář z kitu** (`questionnaire`) s jednou otázkou naráz a polem pro vlastní odpověď. Vynechaná otázka jde Claudovi jako `[No preference]`, tak ji čte Claude Code.
- **Poznámka k plánu patří jen k „ne“**, Claude ji dostane jako důvod. U souhlasu ji Claude Code nemá jak předat, stačí ji napsat jako další zprávu.
- **Formulář MCP serveru se odmítne a thread to napíše.** Jeho pole popisuje JSON Schema s typy a kontrolami, to je práce na vlastní balíček.
- **Zaplnění kontextu roste s každou odpovědí** podle jejích tokenů. Rozpis a velikost celku se ptá `context_usage` jednou po odpovědi, vždy s `detail: summary`: výchozí `full` počítá tokeny voláním API.
- **Fronta je na backendu a v `thread_meta.queue`.** Pokračuje sama jen po hotové odpovědi. Po zastavení, chybě, pádu a restartu čeká, řekne proč a pustí ji až další zpráva uživatele. Zamítnuto: posílat ji dál, další zpráva počítá s odpovědí, která nedoběhla.
- **„Poslat hned“ ukončí odpověď prioritou `now`** (`send_with`). Claude Code ji uzavře sám a session jde dál. Zamítnuto: zastavit a pak poslat, mezi tím by thread selhal nebo by začala jiná zpráva z fronty.
- **`/clear`, `/new` a `/reset` otevřou nový thread** a Claudovi se nepošlou. Claude Code by jimi v téže session začal jiný rozhovor a po restartu by z jednoho threadu byly dva. Ostatní příkazy jdou beze změny, `/compact` zůstává v témže rozhovoru.
- **Konec okna i odebrání workspace mají jednu otázku** na neuložené soubory i na threads, u každého řekne, co se ztratí. Thread v klidu nejmenuje. Na co uživatel jednou odpověděl, se během téhož zavírání neptá znovu.
- **P4 vyšel: crate `markdown` 1.0 dá ze šablony použitelný strom.** Komponenty jsou v něm jako prvky s atributy, i vnořené, v seznamu a uvnitř věty. SQL v atributu smí mít víc řádků, `<`, `>`, `{` i uvozovky (`&quot;` nebo atribut v apostrofech) a místo v textu říká každý prvek. Atributy vlastní řádek nemají, chyba proto ukazuje na začátek komponenty. Neuzavřený prvek nebo uvozovku parser ohlásí až tam, kde na ni čekal, a pak je na stránce jen tahle chyba. Prázdný řádek v dotazu nejde u `Value` ve větě, končí jím odstavec.
- **Strom šablony prochází náš kód, `TextView` kreslí jen text mezi komponentami.** Plugin kitu dostane jeden uzel bez dat a obsah komponenty kit převede na odstavec textu, takže `Section` s tabulkou by nenakreslil. Z jednoho vyhodnocení také vzniká view i Markdown pro agenta. Text jde do kitu jako kus zdrojáku bez odsazení, protože převod stromu zpět na Markdown `markdown` nemá. Zamítnuto: komponenty jako pluginy `TextView`.
- **Hodnoty se do textu vkládají ochráněné zpětnými lomítky, jen kde by jinak něco znamenaly.** Data píšou agenti a nadpis nebo značka v nich nesmí změnit stránku. `snake_case` a `-5` zůstanou, agent čte Markdown sám. Hlídá to test na náhodných textech.
- **Hlavičku šablony čte `yaml_serde`** (MIT nebo Apache 2.0), udržované pokračování `serde_yaml`. Neznámý klíč je chyba. Přečte se i ze šablony, jejíž zbytek je rozbitý, takže v seznamu drží jméno a místo. Zamítnuto: vlastní čtení tří řádků, a `FrontmatterPlugin` kitu, ten umí jen kreslit.
- **`Details` je rozbalovací obsah s titulkem**, jako byl blok `details` ve starých stránkách. Agent dostane obsah vždy, jako část s nadpisem. Detail jednoho záznamu je `Table` nebo `List` s podmínkou na klíč.
- **Formáty hodnot dělá SQL** (`printf`, `date`, `iif`), komponenty žádné nemají. Aplikace sama jen zaokrouhlí desetinná čísla na 15 míst jako SQLite (0,1 + 0,2 je 0.3) a sloupec s čísly zarovná doprava.
- **`null` ve `Value` je pro skrývání totéž co žádný řádek.** `sum` z ničeho vrací řádek s `null`, takže podle doslovného pravidla by se sekce z příkladu v plánu 4.5 neskryla nikdy. Nula něco je, `count(*)` tedy sekci drží. Sekce s chybou, i s chybou v šabloně, se neskryje.
- **Data v `record` jsou text JSON, ne JSONB.** JSONB čte pohled dvakrát až třikrát rychleji (100 tisíc záznamů 15 ms proti 38 ms, optimalizovaně), ale text přečte každý nástroj a na stránku stačí.
- **Jméno druhu se píše do SQL bez uvozovek:** malá písmena bez diakritiky, číslice a podtržítka. Slova SQL a jména tabulek aplikace, i těch z dalších fází, se odmítnou. Vlastnosti se jmenují jakkoli kromě `workspace`, `project` a `key`, v pohledu jsou vždy v uvozovkách. Zamítnuto: přejmenovat vlastnost `key` potichu.
- **Změna schématu záznamy nemění.** Po změně se jednou řekne, kolik jich novému neodpovídá, a čtou se dál. Rozbité schéma nahradí poslední dobré, to je uložené v tabulce `schema`. Bez schématu pohled zmizí, záznamy čekají a řekne se to při každém načtení. Zamítnuto: mazat, a odmítnout nové schéma, dokud mu vše neodpovídá.
- **`$ref` ve schématu smí jen dovnitř souboru.** Sdílené typy v samostatném souboru by se hlásily jako rozbitý druh. Až je budou chtít kroky workflow (fáze 10), spojí je `jsonschema::bundle`.
- **Záznamy odebraného workspace čekají na nový nad stejnou složkou**, stejně jako threads. Zamítnuto: smazat je s ním, stály práci agentů.
- **Dva záznamy se stejným klíčem v jednom zápisu se odmítnou**, druhý by potichu přepsal první.
- **Co smí dotaz šablony, hlídá SQLite:** spojení jen pro čtení, `authorizer` s výčtem povoleného, jeden příkaz, 2 s na dotaz, 16 MB na řádky i na jednu hodnotu. Text SQL se neposuzuje. Tabulky samy číst nejdou, jen pohledy. Soukromé sloupce (koncept, fronta, volby) drží ještě druhé pravidlo, výčet sloupců: `with threads as (select draft …)` si totiž vypůjčí jméno pohledu a SQLite pak čtení připíše jemu.
- **Pohled `threads` má jen to, co je v databázi:** id, workspace, projekt, složku a nepřečteno, a jen u threads, u kterých si Aigent něco pamatuje. Jména a stav drží Claude Code. Zamítnuto: dát do něj koncept nebo frontu, jsou soukromé.
- **O změně dat říká `Store::on_views_changed` jménem pohledu**, a stránka ví, které pohledy četla. Okno tak znovu vyhodnotí jen to, co se mohlo změnit. Uložení konceptu se neohlásí, žádná stránka ho nevidí.
- **Která stránka se nabídne, se ptá bez mezipaměti.** Dotaz se zabalí do `EXISTS`, SQLite pak neřadí a skončí u prvního řádku. Nad 100 tisíci záznamy (optimalizovaně, na vytíženém počítači) trvá 50 šablon po třech dotazech 1 až 2 ms. Když podmínka nenajde nic a každý dotaz projde všechny záznamy, je to 30 až 60 ms na dotaz, tedy 5 až 10 s za všech 150. Okno si proto má u každé šablony pamatovat odpověď a pohledy, které četla, a ptát se znovu jen po jejich změně. Stránka s deseti dotazy, z toho dvěma tabulkami po 5000 řádcích, trvá 0,25 s.
- **Pracuje vždy jeden agent v hlavní složce, bez worktree** (rozhodl uživatel 29. 12. 2026). Měření devíti balíčků ukázalo, že přes polovinu času agentů bralo čekání na překlad a testy. Dva worktree překládaly totéž dvakrát a na osmi jádrech se brzdily. Cena: balíčky nejdou souběžně a commity jdou rovnou do `main`, kontrola orchestrátora přijde až po nich.
- **`checks:phase` se jmenuje `checks:full` a pouští se jen dvakrát**, po fázi 7 a na konci (rozhodl uživatel 29. 12. 2026). Patří do ní i dlouhé náhodné testy. Cena: jejich nález se hledá ve víc balíčcích naráz.
- **Zaškrtnutí v panelu změn je index gitu.** Co uživatel připravil v terminálu, je v panelu zaškrtnuté, commit to vezme a nic se neztratí ani nepřekvapí. Soubor změněný po zaškrtnutí je zaškrtnutý napůl a kliknutí vezme zbytek. Commit tedy bere text ze zaškrtnutí, ne z editoru, a panel řekne, že je soubor neuložený. Zamítnuto: vlastní seznam vybraných souborů jako ve staré aplikaci (`commit --only`), o indexu by lhal.
- **Do repozitáře zapisuje program `git`, čte ho `git2`.** `git2` nepouští hooky, nepodepisuje a nezná filtry uživatele, commit by je mlčky přeskočil. Bez jména a e-mailu commit skončí chybou (`user.useConfigOnly`), git si jinak jméno vymyslí. Commit nemá časový limit, hook může trvat minuty. Zápisy jdou po jednom a čekají na prostředí z login shellu.
- **Co se zahodí, jde nejdřív do koše macOS** jako jedna složka se všemi verzemi, i s tou, která byla jen připravená. Když se to nepovede, nezahodí se nic. Text, který není uložený, zůstane v editoru jako konflikt. Zamítnuto: do koše jen nové soubory, ztratila by se práce v těch změněných, a `git stash`, který by zůstal v seznamu uživatele.
- **Konflikt je druh změny** a připravit do commitu jde, až v souboru nejsou značky. Rozdělaný merge, rebase, cherry-pick, revert a commit mimo větev panel ohlásí nad tlačítkem.
- **Patch se skládá v paměti ze dvou indexů**, do repozitáře se nic nezapisuje. Celý soubor kolem změn má do 2 MB, nad to jen tři řádky, nad 20 MB se soubor neporovnává. V diffu je řečeno, co chybí a proč. Předpony cest jsou vždy `a/` a `b/`, nastavení `diff.mnemonicPrefix` a `diff.noprefix` by jinak změnilo jména.
- **Každá změna souborů pošle `PatchesChanged`**, i když je seznam změn stejný. Načítá se jen diff nebo editor, který je vidět, a stejný patch okno nepřekreslí.
- **Diff si po změně souboru místo hledá sám.** Kit umí jen vyměnit celý patch, přitom se vrátí nahoru a sbalí, co uživatel rozbalil. Řádek nahoře se najde podle toho, co je před změnou a za ní stejné. Na začátku diffu se zůstane na začátku, aby nová první změna byla vidět.
- **Nový soubor nemá v okraji editoru značky**, byl by zelený celý. Značky se počítají v proxy 200 ms po posledním stisku, do té doby je s řádky posouvá kit.
- **Diff nad 400 tisíc řádků se ukáže až na přání.** Patch se skládá a čte na pozadí, na vlákně okna zůstane předání kitu a snímek. Závislosti optimalizované, náš kód ne, počítač zároveň překládal (zátěž 19 až 30):

  | Patch, každý desátý řádek jiný | Od změny po obraz | Předání kitu | Snímek | Další změna |
  | --- | --- | --- | --- | --- |
  | 11 tisíc řádků | 0,15 s | 1 ms | 3 ms | 5 ms |
  | 55 tisíc | 0,7 s | 3 ms | 3 ms | 4 ms |
  | 90 tisíc | 1,4 až 2 s | 8 ms | 8 ms | 10 ms |
  | 270 tisíc | 2,7 až 3,6 s | 14 ms | 2 ms | 4 ms |

  Nad 400 tisíc se neměřilo, proto se okno ptá.
- **Změny procházejí `f7` a `shift-f7`** (diff ve VS Code) a taky `alt-f5` a `alt-shift-f5` (editor ve VS Code). Obě dvojice platí všude.
- **Diff souboru se po commitu nebo zahození zavře**, není co porovnávat. Zůstane ten, jehož soubor není uložený.
- **Tři agenti ve worktree, ale jen jeden překlad naráz** (rozhodl uživatel 29. 12. 2026, nahrazuje jednoho agenta v hlavní složce). Psaní kódu je největší položka a souběhem se zkrátí, překlady se o jádra neperou díky zámku `lockf` v `one-build.sh`. Zavrženo: agenti bez překladu, chyby by se našly až při spojení. Cena: víc konfliktů při slučování a místo na disku.
- **Agent pouští jen testy svého balíčku, všechny běží při sloučení** (rozhodl uživatel 29. 12. 2026).
- **Fáze pro denní práci jdou první:** 4, 6, 8 a 9, potom 7, 5, 10 a 11 (rozhodl uživatel 29. 12. 2026).
- **Diff z chatu ukazuje změnu toho volání nebo tahu**, ne stav proti HEAD. Platí i po commitu a po dalších úpravách. Ze záložky vede tlačítko na soubor, jak je teď, a na diff proti HEAD, když ho git v kořenu hlásí jako změněný. Zamítnuto: diff proti HEAD, po commitu by zmizel a míchal by práci víc tahů.
- **Změna jsou celé texty souboru před a po**, patch se z nich složí až při otevření. Patch, který posílá Claude Code, má místo tabulátorů mezery, změna odsazení by v něm nebyla vidět. Slouží jen jako kontrola počtu řádků. Cena: texty jsou v paměti, dokud je otevřený rozhovor. Navazující úpravy je sdílejí.
- **Soubor je v seznamu tahu jednou**, od stavu před první úpravou po stav za poslední. Je v tom i to, co s ním mezitím udělal formátovač nebo příkaz. Co se vrátilo do původního stavu, v seznamu není. Zamítnuto: samostatný řádek za každou úpravu.
- **Příkazy se v seznamu tahu nehádají.** Rozhovor neříká, které soubory změnil Bash, a říká to nápověda seznamu. Soubor, jehož text rozhovor nemá (třeba velký), v seznamu je, ale diff nenabízí.
- **Uložený rozhovor dostane data o změnách zpátky v sidecaru.** SDK je z `getSessionMessages` i `getSubagentMessages` vynechává, v souboru Claude Code ale jsou. Zamítnuto: skládat změnu z parametrů volání, chybí v nich původní text a čísla řádků.
- **Kliknutí na řádek úpravy otevře diff** a řádek se nerozbaluje. Parametry i výstup volání jsou v diffu.
- **Otázka na úpravu souboru ukazuje diff** proti souboru na disku se třemi řádky kolem. Když se složit nedá (hledaný text v souboru není, soubor je nad 2 MB, patch nad 10 tisíc řádků), zůstane text, který poslal Claude.
- **P6 vyšel: terminál se kreslí po bězích stejného stylu.** Celé okno s terminálem 211 × 53, bez grafické karty, `terminal` a `terminal_view` optimalizované, zbytek našeho kódu ne (v závorce celý `fastdev`): snímek s textem 1,7 ms (4,5), s barvami 1,6 ms (4,1), mimo ASCII 2,3 ms (5,3), každá buňka v jiné barvě 10 ms (30). Emulátor čte 140 až 245 MB/s (24 až 51). Kreslí se přes `canvas` z GPUI, vlastní typ `Element` nebyl potřeba, a z `bezel-terminal` nic.
- **Emulátor má vlastní vlákno, řídí ho entita `terminal::Terminal`, kterou drží `Terminals`.** Dostává příkazy a vrací snímek obrazovky, další až po nakreslení posledního. Skrytý terminál výstup bere, ale nic nekreslí. `Shells` seznam terminálů nevede, vrátí jen proces a jeho výstup.
- **Rychlý výstup brzdí potvrzování:** emulátor hlásí, kolik bajtů zpracoval, a `pty` přestane číst, když je napřed o 512 kB. Program pak čeká v zápisu a `ctrl-c` projde hned.
- **Se zavřeným terminálem skončí všechno, co v něm běží**, i na pozadí a po `nohup`: nejdřív `SIGHUP`, po 120 ms `SIGKILL`. Víc času konec aplikace nedá, GPUI čeká 200 ms. Co má přežít, patří do `tmux`.
- **Před zavřením se okno ptá jen na program v popředí** a na běžící úlohu. Procesy na pozadí by hlásily i pomocníky z profilu shellu. Přepnutí workspace terminály nechá běžet.
- **Shell, do kterého uživatel psal, se po svém konci zavře.** Úloha, shell ukončený signálem a shell, který skončil sám, zůstanou i s výstupem a kódem. Po posledním terminálu se panel schová.
- **Po restartu se vrátí rozložení s novými shelly ve složkách, kde shelly naposledy byly**, ne kde začaly. Úlohy se nevrací, samy by se pustit neměly. Shell se spustí, až když je poprvé vidět, protože do té doby nezná velikost.
- **Zavírání záložky má vlastní tlačítko v jejím názvu.** Křížek z `DockArea` zavře bez otázky.
- **Klávesy v terminálu:** `cmd-t` nová záložka, `cmd-d` a `cmd-shift-d` rozdělení, `cmd-w` zavřít, `cmd-shift-[` a `]` nebo `ctrl-tab` další terminál. `ctrl` se šipkou rozdělí na tu stranu, s `shift` posune předěl, `cmd-shift-enter` ukáže jen jeden, `cmd-f` hledá, `cmd-k` maže. `tab`, `ctrl-g`, `ctrl--`, `f7` a `alt-f5` tam patří programu, ne oknu.
- **Option píše znak klávesnice** (`@` a `{` na české), meta je jen tam, kde klávesa žádný nemá. Skoky a mazání po slovech tím netrpí. Zamítnuto: option vždy jako meta, na české klávesnici by nešly psát závorky.
- **Kurzor nebliká**, v klidu se okno nekreslí. Blikání jde zapnout. Programy smí do schránky psát (OSC 52), ale ne ji číst, jako v Ghostty.
- **Úlohy vypíše program `task --list --json`**, takže jsou v seznamu i ty z `includes`. Když chybí, okno to jednou řekne. Zamítnuto: vlastní čtení YAML.
- **`LocalParts` nabízí terminály a úlohy jen s `with_programs`**, testy tak nikdy nespustí shell uživatele ani nesáhnou na jeho historii.
- **Odpověď serveru patří k textu, na který se okno ptalo.** Zed ji přiřadí k verzi bufferu a místa posune. Okno se ptá jen na dnešní text: změna textu starší otázku zruší i u serveru (`$/cancelRequest`) a pozdní odpověď se zahodí. Posouvají se jen úpravy, které uživatel chce (import po našeptání, úprava více souborů). Když se text na jejich místě mezitím změnil, neudělají se.
- **Po úpravě se nejdřív pošle text, pak otázky.** Našeptávání se ptá hned, na místo kurzoru se kit ptá po 100 ms, barvy po 300 ms klidu a inlay hints po 700 ms. Bez odpovědi do 30 s se otázka zruší.
- **Seznam našeptávání se zužuje v okně**, dokud uživatel píše stejné slovo. Kit neřadí ani nefiltruje, menu by se s každým písmenem zavřelo. Když server řekne, že seznam není celý, ptá se okno znovu a do té doby ukazuje zúžený.
- **Kterou položku uživatel přijal, kit neříká.** Položka, ke které server umí doplnit import, proto nese prázdné úpravy na začátku souboru a jejich počet je její pořadí. Zamítnuto: poznat ji podle vloženého textu, `HashMap` ze dvou crates by se spletly. Import přijde až po slově, je to vlastní krok zpět.
- **O import se okno ptá i serveru, který tvrdí, že ho nedoplňuje.** `rust-analyzer` hlásí `resolveProvider: false`, a přitom import pošle jen takhle. Poznávací znamení je pole `data` u položky.
- **Barvy podle významu jsou dekorace, ne `DocumentRangeSemanticTokensProvider`.** Kit si je u něj drží podle řádků a neposouvá, po každém Enteru by barvy pod kurzorem problikly. Dekorace se posouvají s textem. Barví se jen to, co gramatika nepozná (typy, funkce, vlastnosti, proměnné, konstanty).
- **Úprava více souborů nikdy nezapisuje na disk.** Zavřené soubory se otevřou jako záložky v pozadí a zůstanou neuložené, stejně jako v Zedu. Server se pak zeptá znovu, protože předtím mohl znát jiný text z disku. Změní se všechny soubory, nebo žádný, v každém jako jeden krok zpět. Zamítnuto: zápis zavřených souborů rovnou na disk, nešel by vrátit.
- **Vytvoření, přejmenování a smazání souboru se serveru odmítne** celé i s úpravami textu a okno to řekne. Klient to při startu serveru hlásí.
- **Server smí sám měnit soubory (`workspace/applyEdit`), jen dokud běží příkaz, který uživatel vybral.** Jinak dostane odmítnutí.
- **Skok na definici si pamatuje místo v souboru**, šipka zpět se vrátí na řádek a sloupec. Z více definic se bere první, seznam přijde s referencemi.
- **Když pro Rust nebo TypeScript chybí plugin**, je to jednou v deníku problémů. V okně nejsou příkazy, které by nic neudělaly.
- **Číslo hledání dává okno a roste v celé aplikaci.** Proxy si pamatuje jen nejmenší číslo, které smí běžet. Nezáleží tak na pořadí, v jakém zprávy z vláken na pozadí dojdou, a zrušení může předběhnout start. Zamítnuto: číslo z proxy v odpovědi, výsledky by mohly přijít dřív než ona.
- **První nález jde hned, další po 50 ms**, soubory podle jména. Hledá jedno vlákno, pořadí je tak pokaždé stejné. Zamítnuto: souběžný průchod, seznam by se pod rukou přeskupoval.
- **Hledání končí po 10 tisících shodách** a panel řekne, že je jich víc. Dlouhý řádek (nad 200 bajtů) přijde po částech kolem shod, takže se neztratí žádná a panel nedostane celý minifikovaný soubor.
- **Hledá se v tom, co zná git, a ve skrytých souborech.** Vynechá se, co git ignoruje, složky verzovacích systémů, soubory, které nejsou text v UTF-8 (editor je neotevře), a soubory nad 20 MB. Panel to říká, jen když nic nenašel. Seznam pro paletu má stejná pravidla, jen bez velikosti a obsahu. Pravidla nad složkou platí jen uvnitř repozitáře, jinak by `.gitignore` v domovské složce schoval celý projekt.
- **V otevřeném souboru se hledá v textu editoru**, i neuloženém. Zamítnuto: hledat na disku a řádek po kliknutí dohledat, nový text by se nenašel.
- **Hledání, které nikdo nevidí, se zastaví** a s dalším otevřením panelu začne znovu. Doběhnuté zůstane. Po změně souborů se samo neopakuje, zopakuje ho Enter v poli.
- **Staré výsledky zůstanou, dokud nepřijdou první nové**, jinak by seznam při psaní blikal.
- **Chybný regulární výraz je konec hledání, ne chyba volání.** Rozepsaný výraz je chybný skoro vždy a deník problémů by se jimi plnil. Důvod je pod polem.
- **Co uživatel hledá, není v logu ani ve stavu u problému**, ani v Exploreru. Zapisují se jen přepínače a počty.
- **`cmd-shift-f` hledá označený text doslova**, vypne tedy regulární výraz. Označení přes víc řádků se nebere, hledá se po řádcích.
- **`Searcher` dává seznam všech cest, ne hledání jmen** (`file_paths` místo `search_files`). Paleta ho načte jednou, po změně souborů ho obnoví jen otevřená, jinak až při dalším otevření. Jména se porovnávají na pozadí po každém písmenu bez prodlevy. Explorer hledá stejně, seznam si drží sám.
- **Prázdná paleta začíná souborem, který byl vidět naposled před tímhle**, takže `cmd-p` a Enter přepíná mezi dvěma. Pod otevřenými záložkami jsou zavřené soubory, jen z tohoto běhu.
- **Rychlost hledání**, závislosti optimalizované, náš kód ne, počítač zároveň překládal (zátěž 19 až 22):

  | Co | První výsledek | Konec |
  | --- | --- | --- |
  | Seznam 518 souborů Aigentu | | 6 ms, poprvé i se startem proxy 38 ms |
  | Text v Aigentu | 3 až 10 ms | 17 až 73 ms |
  | `e` v Aigentu, končí na stropu | 1 ms | 5 ms |
  | Seznam 100 tisíc souborů | | 0,2 s |
  | Jméno mezi 100 tisíci | | 7 až 66 ms |
  | Text ve 100 tisících souborů, není tam | | 2,6 s |
- **Jediný hook je před commitem a agent sám nic nepouští** (rozhodl uživatel 29. 12. 2026, nahrazuje testy před sloučením). Dřív se totéž překládalo u agenta, v hooku a znovu při sloučení. Hook testuje změněné crates a všechno, co na nich stojí, sloučení jím prochází taky, protože `git merge` se zastaví před commitem. Po spadlém commitu ověřuje agent zvlášť jen to, co spadlo, a commit zopakuje, až projde všechno z toho. Cena: agent nevidí chybu překladu dřív než při commitu a neukáže, že nový test bez opravy padá. Náhledy a rychlost ověřuje hlavní session.
- **`target/` se zmenšuje samo** (`sweep-build.sh`, rozhodl uživatel 29. 12. 2026). Cargo staré výsledky nemaže, za den jich bylo 235 GB. Nad limitem se smažou jen naše crates, knihovny zůstanou. Limit je 25 GB a hlídá se před každým commitem, i ve worktree: s 50 GB jen při sloučení měly tři složky dohromady přes 120 GB. Zamítnuto: `cargo-sweep`, verze 0.8 nezná nové rozložení složky a nic nenajde.
- **Profil `ci` se jmenuje `checks` a ladicí informace jsou jen v profilu `debugging`** (rozhodl uživatel 29. 12. 2026). Ostatní mají jen čísla řádků, aby deník chyb řekl, kde aplikace spadla.
- **Nejvýš dva worktree** (rozhodl uživatel 29. 12. 2026), kvůli místu na disku.
- **Server skončí 2 minuty po zavření posledního souboru svého jazyka**, ne hned. Při startu čte celý projekt a zavřít a otevřít soubor je běžné. Konec je `shutdown` (čeká se 2 s), `exit` (1 s) a teprve pak kill. Bez otevřeného souboru se kvůli tomu proces nebudí, čeká se jen na nejbližší konec.
- **Spadlý server se sám nespustí**, okno to řekne a spustí ho příkaz Restart Language Servers (`cmd-k cmd-r`). Zamítnuto: pár pokusů s prodlevou, server, který padá na souboru, by padal dál.
- **Konec aplikace počká na servery nejvýš 4 s**, volání je synchronní. Zamítnuto: `on_app_quit` s futurou, GPUI jí dá jen 200 ms.
- **Symboly mají v paletě `=` (soubor) a `%` (projekt)**, protože `@` jsou threads a `#` je text. Na české klávesnici jsou na jedné klávese. Klávesy `cmd-shift-o` a `cmd-t`, v terminálu dál `cmd-t` otevře terminál. Symboly projektu se ptají serverů otevřeného souboru, jinak by dřív odpověděl server jiného jazyka, že nic nezná.
- **Reference jsou panel v sidebaru**, stejný seznam jako hledání. Reference jsou seznam vždy, implementace a typy jen když jich je víc, jediná je skok. Definice s více cíli otevře stejný seznam. Řádky otevřených souborů jsou z editoru, zavřených z disku. Seznam má strop 2000 míst.
- **Formátování před uložením má 1,5 s** a je po startu vypnuté, zapíná se příkazem a pamatuje se v `Layout`. Když server neodpoví, odmítne nebo se text mezitím změní, uloží se text, jak je, a v logu je varování.
- **Úprava celého textu se rozloží na nejmenší části**, hlavně na mezery. Některé servery posílají celý soubor jako jednu úpravu a kurzor by skočil. Je to pořád jeden krok zpět.
- **Seznam problémů se obnovuje nejvýš jednou za 300 ms** a jen když server řekl něco jiného. Hinty a poznámky jsou schované za tlačítkem s počtem, `rust-analyzer` jich má stovky. Varování ve status baru jsou jen varování, dřív se počítaly i hinty.
- **Problémy jsou jen to, co server poslal sám.** Bez otevřeného souboru jazyka žádný server neběží a seznam je prázdný.
- **Worktrees zná git, v databázi je jen jejich projekt.** Id worktree je jeho složka, takže worktree z terminálu nebo od Clauda nepotřebuje záznam a objeví se sám. Bez projektu je na přehledu workspace a jde přesunout k projektu. Zamítnuto: seznam v databázi, rozcházel by se s gitem. Zamítnuto: jméno worktree v gitu jako id, po odebrání ho dostane jiný.
- **Řádek worktree přežije jeho konec.** Podle složky se dál najdou rozhovory, které v ní běžely, a zůstanou u projektu, i když worktree odebral někdo jiný. Claude Code sám hledá jen ve worktrees, které git zná teď. Nový worktree ve stejné složce proto patří ke stejnému projektu. Kam thread zařadil uživatel, platí víc než složka zaniklého worktree, i když řekl „žádný projekt“.
- **Projekt patří k hlavní složce workspace, ne k jeho id.** Odebraný a znovu přidaný workspace má projekty zpátky, stejně jako threads a záznamy, takže se na ně při odebrání nikdo neptá.
- **Worktree dělá a odebírá program `git` na vlákně, které si ho vyžádalo, ne v proxy.** Hook po checkoutu může trvat minuty a fronta proxy by zatím držela i commit v hlavní složce. Hook, který selže, worktree nezruší, je to v deníku.
- **Obvyklé místo je `.claude/worktrees/<větev>` v hlavní složce**, kam je dává i Claude Code. Když ho git neignoruje, zapíše se do `.git/info/exclude`, jinak by v hlavní složce byl každý soubor dvakrát. Zamítnuto: `.gitignore`, měnil by se soubor uživatele.
- **Odebrání worktree má vždy jednu otázku**, která jmenuje změněné soubory, to, co git ignoruje, commity, ke kterým nic jiného nevede, neuložené texty, Clauda a programy v terminálech. Smazání větve je vlastní tlačítko. Obsah změněných a jednotlivých ignorovaných souborů jde nejdřív do koše, ignorované složky (`target/`) ne.
- **S odebráním jde do backendu i to, s čím uživatel souhlasil.** Když je to mezitím jinak (další soubor, commit, jiný čas změny), neodebere se nic. `--force` dostane git jen se souhlasem se změnami. Zamítnuto: příznak „vynutit“, mezi otázkou a odebráním by šlo přijít o práci.
- **Zamčený worktree se neodebere nikdy**, okno řekne důvod. Claude Code zamyká worktree svého agenta, dokud v něm pracuje. Odmítne se i worktree se submoduly, s jiným repozitářem nebo worktree uvnitř a ten, který je sám workspace.
- **Proxy složky skončí 10 minut poté, co ji nikdo nepotřebuje.** Potřebuje ji okno, které nad ní pracuje, otevřený dokument, terminál a běžící volání. Hlavní složka zobrazeného workspace běží vždy, podle ní se pozná změna worktrees. Zamítnuto: konec hned po přepnutí, jazykový server se rozbíhá minuty.
- **Kořen nástrojů se pamatuje jako složka v `layout`** a po startu počká na seznam worktrees. Když jeho worktree zmizí, nástroje přejdou do hlavní složky.
- **P5 vyšel celý: spojení kroků jde ověřit při tvorbě.** Porovnává se jen to, co má jasný význam (`type`, `properties`, `required`, `items`, `additionalProperties`, `enum`, `const`), meze zkontroluje celé schéma za běhu a `anyOf` a podobné se odmítnou. Povinná vlastnost musí být povinná i na druhé straně, jinak by krok selhal, až když je předchozí zaplacený. Zamítnuto: hledat podmnožinu obecně, pro JSON Schema to nejde rozhodnout vždy a chyba by nebyla srozumitelná.
- **Každou vlastnost vstupu dává právě jeden krok.** Když ji mají dva, workflow se odmítne. Zamítnuto: poslední vyhrává, nebylo by vidět, odkud hodnota je.
- **Běh může dostat vstup** (`input` workflow, `NewRun::input`), kroky ho berou jako `from: ["run"]`. Bez něj by `fetch` na začátku neměl z čeho složit adresu a na každý úkol by bylo jiné workflow.
- **Po chybě kroku nezačne žádný další, ani nezávislý.** Běh nejde navázat, takže by se platilo za práci, která se při opakování zaplatí znovu. Co běží, doběhne, zaplacené už je. Zamítnuto: nezávislé větve dokončit.
- **Cena běhu má strop předem:** nic se neopakuje, každý krok běží nejvýš jednou a agent má `max_cost_usd` (výchozí 1 USD), `max_turns` a `minutes`. Model je povinný, výchozí model účtu může být ten nejdražší. Totéž workflow nejde v projektu pustit dvakrát naráz.
- **Zastavení napřed řekne Claudovi, ať přestane, a čeká 5 s na cenu**, teprve pak ho ukončí. Zamítnuto: zahodit krok hned, cena by se nikdy nezjistila.
- **Přerušený běh je `failed` s vysvětlením na kroku**, ne nový stav. Okno i šablony chybu kroku už ukazují. Že běh nikdo nevede, se pozná podle zámku souboru `runs/<běh>/lock`, takže druhý Aigent nad stejnou složkou cizí běh neukončí. Zamítnuto: číslo procesu v databázi, systém ho dá časem jinému.
- **Agent čte jen ve své složce, protože čtecí nástroje nemá mezi povolenými.** Claude Code je ve složce dovolí sám a mimo ni by se ptal, což je v kroku zákaz. `Edit` a `Write` mají pravidlo s cestou složky. `Bash` omezit nejde a dokument to říká.
- **Rozhovor kroku si Claude Code neukládá** (`persist_session`), jinak by každý krok byl mezi threads uživatele. Náš záznam je v `runs/`.
- **Chyba kroku neobsahuje, co Claude napsal ani co server poslal**, protože okno chyby běhů píše do deníku. Kontrola schématu říká jen místo a důvod. Nevyhovující výstup zůstane v databázi u kroku.
- **Tajemství v hlavičce je jméno proměnné prostředí.** Hodnota jde jen přes `https`, jen na server z workflow a ne za přesměrováním jinam, v odpovědi se nahradí. Zamítnuto: klíčenka systému, potřebuje vlastní okno na zadání.
- **Server v adrese nesmí přijít ze vstupu.** Vstup může být z cizí odpovědi a určoval by, kam se pošle tajemství.
- **Části odpovědi vybírá JSONPath** (crate `serde_json_path`, MIT, RFC 9535) nebo regulární výraz. Zamítnuto: vlastní zápis cest.
- **Zkusit jde jen krok, který nic nestojí.** U agenta by zkouška byla placený běh bez záznamu a bez zastavení.
- **Záznam z kroku je celý výstup** jako jeden záznam druhu svého schématu. Seznam uvnitř projde v šabloně `json_each`. Zamítnuto: záznam na každou položku seznamu, krok by potřeboval druhé schéma a další kontrolu.
- **Co se psalo v běhu, se po 30 dnech maže při startu.** Řádek běhu s výstupy, chybami a cenou zůstane.
- **Seznam běhů nečte soubory**, zná jen časy a ceny. Tokeny a nástroje dá `Engine::run` pro jeden běh.
- **Stránka jsou data** (`page::Content`), i s řádky dotazu. Vrací ji `page::Source` a `page_view` ji jen kreslí. Zamítnuto: Markdown jako dřív, tabulka by přišla o posun a rozbalené části o svůj stav.
- **`fake_world` hraje stránky stejnými šablonami**, jen dotazy za databázi zodpoví malá náhrada, která umí `select <sloupce> from <druh>`. Zamítnuto: SQLite v paměti, id workspaces a projektů by se rozcházela s vymyšleným světem. Každý workspace tu má vlastní šablony, aby mohl mít stránky ze svých skutečných souborů.
- **Co se má znovu vyhodnotit, ví `LocalPages`, ne okno.** U každé stránky si pamatuje pohledy, které četla, a pošle `News::Page` jen pro tu, kterou někdo četl, a jen jednou do dalšího čtení. U seznamu si pamatuje, zda se stránka nabízí. Změny sbírá 100 ms, agent zapisuje mnoho záznamů naráz. Zamítnuto: poslat oknu jména pohledů, muselo by znát databázi.
- **Id stránky je cesta souboru i s `.mdx`.** Jinak by stránka `guides.mdx` a složka `guides` měly ve stromu stejné id.
- **Chyba schématu přijde událostí `PageProblems`**, a co se zjistí před otevřením okna, počká na prvního posluchače. Zamítnuto: přidat ji k seznamu stránek, dozvěděl by se ji jen ten, kdo otevře panel, a při každém obnovení znovu.
- **Výchozí stránky se přidají jednou za život databáze**, značka je v `ui_state`. Kdo je smaže, už je nedostane. Ukázka se nepřidá, když uživatel má vlastní schéma `decision`.
- **Přehled workspace je bez seznamu threads.** Pohled `threads` nemá jména ani stavy a drží je Claude Code. Ukazuje jen počet nepřečtených podle složky, to databáze ví přesně. Zamítnuto: ukládat jména a stavy, byla by to druhá pravda, která se rozejde. Seznam je v okně na přehledu.
- **Nástroje Clauda jsou tři a povolené jsou jménem**, ne vzorem `mcp__host__*`, ten by pustil i nástroj, který přibude. Hlídá to test se skutečným Claude Code: stránku přečte bez otázky, na zápis souboru se dál ptá.
- **Část stránky se hledá podle nadpisu v Markdownu**, takže jde přečíst i část textu, který žádnou `Section` nemá.
- **Markdown s diagramy, vzorci a upozorněními je v `ui`**, chat a stránky mají stejný. V šabloně jsou vzorce jen mezi `$$`: se samotným `$` by dvě ceny na řádku schovaly komponentu mezi sebou.
- **Odkazy v šabloně vedou podle cest souborů**, bez vlastní syntaxe. Cesta s `.mdx` je stránka, jiná je soubor ve složce, nad kterou pracují nástroje.
- **Editor workflow je záložka vedle souborů, ne stránka.** Neuložené hlídá stejná otázka jako u souborů (`WindowState::leave`), `cmd-s` a tečka fungují stejně. Zamítnuto: stránka (`View`), každý klik v postranním panelu by se musel ptát.
- **Rozepsané workflow je JSON měněný na místě.** Pole, které okno nezná, tak zůstane. Zamítnuto: typ v Rustu, při uložení by se o neznámé přišlo. Co se zapsat nedá (nedopsaný JSON, dvě stejná jména kroků), zůstane jen v poli a uložení se do opravy odmítne.
- **Formulář se tvoří ze schématu nastavení** a stejný je pro vstup běhu i zkoušku kroku. Víceřádkový text pozná podle `contentMediaType`. Zamítnuto: vlastní formulář pro každý brick, nový brick by potřeboval i okno.
- **Kroky, ze kterých jde brát vstup, určuje engine** (`Engine::joints`), i s důvodem, proč to u ostatních nejde. Zamítnuto: porovnávat schémata v okně, byla by to druhá pravda.
- **Brick kroku nejde změnit**, jen přidat jiný krok. Nastavení jednoho bricku druhému nic neříká a zmizelo by.
- **Se startem jde do backendu nejvyšší cena, se kterou uživatel souhlasil** (`NewRun::max_cost_usd`). Když workflow mezitím může stát víc, běh nezačne.
- **Konec běhu je vlastní událost** (`RunEnded`). Zamítnuto: porovnávat dva seznamy běhů, krátký běh by mezi nimi začal i skončil a o cizím workspace by se nevědělo. Oznámení dostane jen ten, kdo se na běh nedívá.
- **Změny běhů se sbírají 200 ms a celý se čte jen otevřený běh.** Když něco běží, čte se jednou za sekundu, aby šel čas. Jinak žádný časovač není.
- **Worktree, kde běží workflow, nejde odebrat**, dokud se běh nezastaví. Agent by přišel o složku uprostřed placené práce.
- **`Verdict` a role agentů jsou pryč**, engine je nemá odkud vzít. Prompt v detailu agenta je ten, který Claude opravdu dostal.
- **`fake_world` kontroluje workflows stejným kódem jako engine** (`workflow::Checker`), jen stránky v kontextu agenta nehledá. Běhy si vymýšlí. Zamítnuto: vlastní zjednodušená kontrola, testy okna by zkoušely něco jiného než aplikace.
- **Nastavení je tabulka `SETTINGS` v crate `settings`** (klíč, název, popis, druh, meze). Kreslí se z ní okno, kontroluje soubor a hlídá schéma. Zamítnuto: pole okna psaná ručně, rozešla by se se souborem.
- **Soubor se čte hodnotu po hodnotě.** Chybná se ohlásí s řádkem a drží svou poslední dobrou hodnotu, ostatní platí. Text, který není TOML, nechá v platnosti všechno a okno do něj nic nezapíše. Zamítnuto: odmítnout celý soubor kvůli jednomu překlepu.
- **Změna v okně platí hned a do souboru jde za 400 ms**, číslo se píše po číslicích. Co ještě čeká, se dopíše při konci aplikace.
- **Crate `config` a `structdesc` se nevrátily**, stačí `serde` a `toml_edit`, který umí změnit jednu hodnotu a nechat komentáře.
- **Vynechaná nastavení starého okna:** velikosti a barvy jeho částí, ikonový motiv, modální editor, našeptávání a inlay hints, blikání kurzoru, profily terminálu, aktualizace a nastavení pluginů. V novém okně je nic neposlouchá.
- **`format_on_save` z rozložení okna se nepřevádí.** Kdo ho měl zapnutý, zapne ho znovu. Zamítnuto: převod, který by jednou zapsal do souboru uživatele něco, o co neřekl.
- **Automatické uložení je ve výchozím stavu vypnuté, neformátuje** a neuloží soubor, který se mezitím změnil na disku, nebo když se právě skládá znak. Formátování by měnilo text pod rukou.
- **Výchozí klávesy jsou jen v `defaults/keymap.toml`** a váže je jedno místo (`workbench/src/keymap.rs`): klávesy kitu, výchozí, uživatelovy. Po změně se naváží všechny znovu. Zamítnuto: vázat je dál v kódu jednotlivých views, odebraná klávesa by se tam vrátila a nebylo by vidět, co platí.
- **Klávesa bez `context` platí všude i nad výchozí klávesou s místem**, tak to má GPUI. Odebrání (`-akce`) platí také jen v zadaném místě, nebo všude.
- **Klávesa se kontroluje proti seznamu jmen.** GPUI vezme za klávesu každé slovo a překlep by jen nic nedělal.
- **Nastavení je stránka ve středu, ne zvláštní okno.** Aplikace má jedno okno a šipky zpět a vpřed ho umí opustit. Zamítnuto: dialog, nebyl by vedle něj vidět výsledek změny.
- **Písmo je vždy z nastavení, i když ho motiv má.** Jinak by nebylo jasné, co změna písma udělá.
- **Výchozí motiv zůstal One Dark**, podle systému se okno řídí, až když to uživatel zvolí.
- **Ikony souborů jsou ze Seti UI** (MIT), 74 obrázků přímo v programu, v barvách motivu. Zamítnuto: Material Icon Theme (vlastní barvy a přes tisíc souborů) a ikony Zedu (GPL). Jazyk bez obrázku má list s kódem z Lucide.
- **Pravidlo `button-tooltip` hlídá tlačítka kitu a `Role::Button`**, ne každé `on_click`. Řádky seznamů a karty by jinak musely mít tooltip, který jen opakuje jejich text.
- **`xtask/unread.txt` zmizel i s kódem, který v něm byl:** požadavky proxy na založení, přejmenování, zkopírování a zahození souborů, `git show HEAD:`, stav starého stromu, RPC přes stdio, snippety, mezipaměť diagramů, režim bez sítě. Kdyby je něco znovu potřebovalo, jsou v tagu `floem-final`. Debugger pluginů, `lsp` a ikony pluginů v `plugin_host` zůstaly, čte je sám `plugin_host`.
- **Příkazy mimo rozsah:** hierarchie volání, větve a adresa na serveru, náhled Markdownu, víc oken a jejich záložek, nový soubor (chybí Uložit jako), inlay hints, instalace do `PATH`, debugger, složky pluginů a gramatik, editor kláves a barev.
- **Verze Rustu je pevná v `rust-toolchain.toml`** (rozhodl uživatel 30. 12. 2026). Nová verze přináší nová varování a ta by shodila kontroly bez změny kódu. Zvyšuje se ručně, i se součástmi a cílem pro `task mac:binary`.
- **Pravidla clippy jsou v `[workspace.lints]` a jsou to chyby** (rozhodl uživatel 30. 12. 2026): `unwrap_used`, `let_underscore_must_use`, `allow_attributes_without_reason`, `redundant_clone`, `dbg_macro` a `todo`. Varování `checks:lint:fix` jen vypíše, chyba ho shodí. Překlad a testy pravidla clippy nevidí, commit tedy nezdrží. `claude-agent` má vlastní přísnější tabulku, crate nemůže společnou převzít a zároveň rozšířit, proto v ní pravidla jsou podruhé.
- **Výjimka z pravidla je `#[expect]` s důvodem, ne `#[allow]`.** Když přestane být potřeba, překladač to ohlásí. Tak se našly čtyři výjimky, které nic nekryly, a kód v `plugin_host`, který nic nevolalo. `unwrap` smí zůstat v testech a jejich pomocných funkcích. Kde selhání vylučuje stav programu, je `expect` s větou, proč.
- **`claude-agent` píše do `tracing`, co zahodí:** zavřený kanál na úrovni `trace`, soubor, který nejde smazat, a proces, na který nejde počkat, jako varování. Do zprávy nejde obsah události ani odpovědi.
- **`unsafe` je chyba v celém workspace** (rozhodl uživatel 30. 12. 2026). Výjimka je `#[expect(unsafe_code, reason = "…")]` na místě a důvod jmenuje, co bezpečné volání neumí. Každý blok má komentář `// SAFETY:`. V kódu aplikace zbylo pět výjimek: registrace terminálu v polleru (`alacritty_terminal`), načtení gramatiky a její funkce (cizí knihovna v C), dotaz před koncem aplikace (GPUI nedává jak rozšířit delegáta) a převzetí prostředí login shellu. V testech patnáct: proměnné prostředí, cesta k nastavení v `git2` a volání přes `objc2`.
- **Procesy terminálu se ptají systému přes `libproc` a `rustix`**, ne přes holé `libc`. `libproc` nemá typ pro složku procesu na macOS, proto mu ho `pty` dává sám přes jeho trait `PIDInfo`. `libproc` si vazby generuje nástrojem `bindgen`, sestavení tedy potřebuje `libclang` z Command Line Tools.
- **Převzetí prostředí login shellu je dočasná výjimka.** `environment.rs` přepisuje prostředí běžícího procesu, když už běží jiná vlákna. Zmizí s crate `process`, který bude jediný spouštět programy a prostředí jim předá. Vznikne při rozdělení na crates podle částí.
- **Provázanost modulů hlídá `cargo coupling` v `checks:full`** (rozhodl uživatel 30. 12. 2026). Meze jsou stav při zavedení (známka C, 13 kruhů) a smí se jen zpřísňovat, cíl je B a žádný kruh. C dostane každý projekt s jediným vážným nálezem a D až s vážným nálezem u více než 5 % vazeb, zhoršení proto dřív zachytí počet kruhů. Historie gitu se do brány nepočítá (`--no-git`), známka by se měnila i bez změny kódu. Nález „na modulu závisí mnoho jiných“ jde pro jmenovaný modul vypnout v `prelude_modules`, není to potřeba a nedělá se to: říká, co rozdělit.
- **Program v TypeScriptu je v `claude_agent/`, crate v `crates/claude_agent`** (rozhodl uživatel 30. 12. 2026). Dřív bylo obojí v `sidecar/`, starší zápisy výše tak mluví o ní. Původní projekt `~/code/ade/claude-agent` už zdrojem není.
- **Verze programu je v `claude_agent/package.json`** a je to jméno složky, kam se rozbalí: `~/.aigent/bin/claude_agent/{verze}/`. Dřív to byl otisk obsahu v `~/Library/Caches`, který nic neříkal. Hook odmítne změnu programu bez vyšší verze a crate za běhu odmítne program, který hlásí jinou. Zamítnuto: registr se stahováním jako v Zedu, Verdaccio a příkaz `upgrade` z Cliffy. Přidaly by mezi úpravu a spuštění krok navíc a oba konce jsou ve stejném repozitáři.
- **Program, který neodpovídá zdrojům, je chyba překladu, ne varování.** Úloha zapíše součty zdrojů přes `shasum` a `build.rs` je porovná. Čas souboru nestačí: `git checkout` ho mění i bez změny obsahu. Bun se dál pouští jen z Tasku.
- **Rozbalený program nese čas svého sestavení**, podle něj se pozná jiné sestavení stejné verze. Zamítnuto: soubor s otiskem vedle, dva Aigenti naráz by ho mohli nechat u cizího programu.
- **Testy sdílí jednu složku s rozbaleným programem** (`paths` s funkcí `test-support`). Má 75 MB a pro všechny je stejný.
- **Celá skupina `clippy::pedantic` je chyba, bez plošných výjimek** (rozhodl uživatel 30. 12. 2026). Výjimka je jen `#[expect(clippy::…, reason = "…")]` na místě. Jsou to hlavně: převod čísla, u kterého důvod říká jeho mez, funkce, která je jen tabulka nebo rozcestník s jednou větví na zprávu, struktura s nezávislými přepínači a zápis, který se čte po dvojicích nebo šesticích číslic (barva, práva souboru v gitu).
- **Každá veřejná funkce s `Result` říká v oddílu `# Errors`, kdy selže.** Druh chyby jmenuje odkazem (`ErrorKind::NotFound`), ostatní větou. Metody traitů ho mají u traitu, ne u implementace.
- **Nikde není `use …::*`** kromě `super::*` v testech a `prelude::*`. Soubor tak říká, co z kitu používá, a nové jméno v kitu ho nemůže změnit.
- **`claude_agent` má společná pravidla.** Vlastní tabulka zmizela, protože přísnější je teď celý workspace. Navíc má v kořeni jen `forbid(unsafe_code)` a `deny(missing_docs)`.
- **Prostředí login shellu dostane každý spouštěný program zvlášť** (`process::Environment`, 30. 12. 2026). Ruší to dočasnou výjimku výše: aplikace si vlastní prostředí za běhu nemění a `unsafe` pro něj zmizel. Prostředí jde v konstruktoru přes `Roots` do proxy, ke gitu, jazykovým serverům a terminálům, stejně tak ke Claudovi. Zamítnuto: jedno globální prostředí, testy by ho nemohly nahradit bez `set_var`.
- **Čeká až ten, kdo program spouští.** Jazykový server tak nenaběhne dřív, než je známá uživatelova `PATH`. Nový shell nečeká, přihlašovací shell si prostředí udělá sám.
- **Server pro síť (`https_proxy`) se bere z prostředí uživatele** a předává se `http_client`, který sám prostředí nečte. Platí i `no_proxy`.
- **Skripty sestavení (`build.rs`) spouští programy přímo.** Nejsou součást aplikace a mají prostředí od Carga.
- **Soubory čte a zapisuje jen crate `fs`**, `std::fs` odmítne clippy i v testech (30. 12. 2026). Funkce jsou z `fs-err`: chovají se stejně jako ty ze `std` a jejich chyba jmenuje soubor. Vlastní jsou jen `replace` (celý soubor naráz, odkaz a práva zůstanou), `read_if_any` a `watch`. Díky stejným jménům nepotřebuje výjimku ani `proxy`, `rpc` a `plugin_host`. Zamítnuto: trait nad diskem s falešným diskem v paměti jako v Zedu, falešné jsou u nás celé části.
- **Soubory složky jsou část `explorer`, ne `fs`** (30. 12. 2026), v potvrzené mapě byly pod `fs`. `fs` stojí úplně dole a čte ho i `proxy`, takže nemůže znát proxy, která složku sleduje. Jméno je podle panelu, který část ukazuje.

## Konec `proxy` a `rpc`

- **Prostředník mezi částmi a diskem zanikne** (rozhodl uživatel 30. 12. 2026). `proxy` a obálky zpráv v `rpc` měly smysl pro vzdálený počítač, a ten nechceme. Každá část dostane vlastní vlákna a svoje události hlásí přímo. Git, hledání, sledování souborů a servery zůstanou, jen se přestěhují.
- **Zůstáváme u pluginů Lapce ve WASM** (rozhodl uživatel 30. 12. 2026). Vybrané pluginy i se servery budou v soukromém repozitáři `aigent-plugins`, protože adresy, ze kterých si servery stahují, přestávají platit: `lapce-toml` už dostává 404. Zamítnuto: rozšíření Zedu (Rust, TypeScript, JSON a YAML v nich nejsou, Zed je má zabudované) a vlastní formát.
- **Sledování souborů je v `fs` a jedna složka má jedno sledování pro všechny** (`fs::Watches`). Kdo se přihlásí k cestě, dostane `Subscription` a jeho funkce slyší změny, dokud ji nezahodí. Přihlášení ke stejné složce sdílejí jedno sledování systému, soubor ve složce sledované do hloubky nemá vlastní a sledování systému skončí s posledním, kdo ho potřebuje. Důvod je stejný jako u souboru ve sledované složce: macOS při každé změně seznamu zastaví hlášení všech ostatních asi na 0,1 s, a části, které dřív obsluhovala jedna proxy (git, explorer, otevřené soubory), by si jinak tutéž složku sledovaly každá zvlášť. Hlášení jedné cesty dál spojuje `fs::Quiet` (50 ms klidu, nejdéle 500 ms). Zvoleno volání funkce, ne kanál: každý odběratel už vlastní kanál nebo vlákno má a `fs` tak nezná jeho typ. Funkce běží na vlákně sady, proto hlášení jen předá dál. Sdílí se uvnitř jedné sady `Watches`: části mají společnou, každá proxy svou, dokud nezanikne.
- **Hledání a explorer čtou disk přímo přes `fs`.** Hledání běží na vlastním vlákně v `search`, explorer čte složky a sleduje je v `explorer`. Společné mají jen `fs::LeftOut` (co uživatel vynechal), proto je v `fs`. Průchod složkou potřebuje jen hledání, tak zůstal v něm. Zamítnuto: celý průchod do `fs`, na kterém stojí skoro všechno, a závislost jedné části na druhé.
- **Texty otevřených souborů jsou v `buffer::OpenFiles`**, jedny pro celé okno. Kdo má soubor otevřený, drží `OpenFile` a mění přes něj text, zahozením soubor zavře. Nezůstane tak text po proxy, která skončila. Soubor otevřený přes dvě složky má text, který byl řečený naposled. Dnes je plní proxy, později `document`. Do té doby hledání nečeká na úpravy, které proxy ještě nepřečetla, třeba když právě ukládá velký soubor.
- **Explorer sleduje jen složku, nad kterou pracují nástroje**, od chvíle, kdy se ukáže. Dřív se sledovala od prvního dotazu na proxy a ještě 10 minut po odchodu. Začátek sledování se hlásí jako změna: kdo četl soubory dřív, přečte je znovu. Zamítnuto: sledovat až při čtení složky, seznam pro paletu by bez otevřeného exploreru zastaral.
- **Git pracuje bez proxy a na nikoho nečeká** (`LocalRepositories`). Změny jednoho repozitáře (příprava, commit, zahození) jdou po jedné v pořadí, jak přišly, protože git by druhou souběžnou odmítl. Fronta patří k vlastní složce gitu, takže commit v jednom worktree nedrží druhý. Čtení na ně nečeká a běží na vlákně toho, kdo se ptá. Kdo se zeptá na stav, když se zrovna čte, dostane až následující čtení a sdílí ho se všemi, kdo čekají. Zamítnuto: vlastní vlákno pro každou složku.
- **Stav gitu se čte znovu jen po hlášení sledování a jen u složky, kterou někdo používá.** Používaná je od prvního dotazu, dokud okno neřekne, že pracuje jen nad jinými (`Folders::watch`: hlavní složka, složka nástrojů a složka záložky). Worktrees sledují repozitář workspace, který je vidět. Složka v okně tak má jedno sledování, proxy má do svého konce vlastní.
- **Soubor repozitáře mimo složku se sleduje, až když se na něj někdo podívá.** Zamítnuto: sledovat celý repozitář, může jím být domovská složka a ta se mění pořád.
- **Změny se hlásí po 50 ms klidu, nejdéle po 500 ms** (`fs::Quiet`, dřív `QuietPaths`), i v gitu a exploreru, kde se předtím čekalo vždy 500 ms. Co přijde během čtení, spojí se do dalšího. Kopie, kterou dělá ukládání, čeká dál celých 500 ms, protože velký soubor se ukládá déle než 50 ms a strom by se četl zbytečně. Zamítnuto: pevná pauza 500 ms mezi hlášeními, druhá z dvou samostatných změn by na ni čekala. `folder_speed` po přesunu: git ví o novém souboru za 114 ms (medián, 95 % 138 ms, zátěž 141), dřív za 571 ms.
- **Když systém přizná, že změny ztratil** (`Report::Missed`), čte se všechno znovu: strom, stav gitu, worktrees i otevřené soubory.
- **Přepnutí větve, založení repozitáře a adresa souboru na serveru se nepřenesly**, nic je nevolalo.
- **Terminál nahradí Ghostty** (schválil uživatel 30. 12. 2026) a řídí ho jen nastavení Aigentu, ne config Ghostty.
- **Ladění (DAP) se nepřenáší.** V okně nemá žádné ovládání a nic ho nevolá.
- **Rychlost před změnou**, kopie Aigentu o 4 353 souborech, `folder_speed` z crate `window`, počítač zároveň pracoval (zátěž 15). Dvě měření se lišila do 5 %, proto je tu jedno:

  | Co | Medián | 95 % |
  | --- | --- | --- |
  | Klávesa v terminálu a její ozvěna | 0,14 ms | 0,24 ms |
  | Klávesa, když se ukládá soubor o 15 MB | 200 ms | 205 ms |
  | Uložení souboru o 15 MB | 203 ms | 208 ms |
  | Seznam souborů | 16 ms | 20 ms |
  | Hledání, první výsledek | 111 ms | 118 ms |
  | Hledání, konec | 133 ms | 149 ms |
  | Git ví o novém souboru | 571 ms | 575 ms |

  V klidu má proces nad jednou složkou 23 MB a 10 vláken, nad pěti 25 MB a 34 vláken, tedy 6 vláken na složku.
- **První výsledek hledání není pomalý, 111 ms je vlastnost měření.** `folder_speed` hledá bez výchozího `left-out`, takže napřed projde složku `.git`: je podle jména první a z 4 951 souborů jich má 4 131. S výchozím nastavením má `search_speed` nad stejným klonem první výsledek za 2 až 9 ms a konec za 48 až 177 ms, s `.git` první za 324 až 1 087 ms (zátěž 39 až 49, pokaždé tři běhy). Zamítnuto: hledat souběžně a výsledky řadit, za složitost by to uživateli nic nepřineslo. `folder_speed` po přesunu (4 951 souborů, zátěž asi 24): seznam 19 ms, první výsledek 148 ms, konec 174 ms.
