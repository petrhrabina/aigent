# Rozhodnutí

Co bylo při přestavbě Lapce na Aigent rozhodnuto bez uživatele, a proč. Co rozhodl uživatel, je v popisech PR a v `CLAUDE.md`.

## Licence a převzatý obsah

- **Ze Zedu se nekopíruje kód.** Jeho crates jsou GPL, Lapce je Apache 2.0. Výjimky mají volnou licenci: barvy tématu One (MIT, text v `defaults/one-dark-theme.LICENSE`) a protokol `agent-client-protocol` (Apache 2.0).
- **Diagramy Mermaid kreslí `merman`.** Některé jeho nepřímé závislosti jsou pod MPL 2.0. Ta platí po souborech a na náš kód se nerozšiřuje.
- **Lapce je v okně About mezi zdroji.** Jeho weby, Discord a Matrix tam nejsou, patří původnímu projektu.

## Crates

- **Názvy crates jsou bez předpony.** Konfigurace je `settings`, klávesy `keypress`. Crate `lapce` a typy `Lapce…` zůstávají, aby šly přebírat změny z původního projektu.
- **`workbench` se dál nedělí.** Dvacet dva jeho modulů tvoří kruh. Podle `task crates:analyze` se `workbench` překládá asi 8 s od nuly a po změně souboru trvá celý lokální překlad 5 až 9 s. Rozdělení by ušetřilo nejvýš pár sekund a znamenalo by přepsat vazby mezi oknem, panely a editory. Pravidlo `module-cycle` hlídá, že kruh neroste.
- **Co je `pub`, hlídá `cargo xtask lint` podle jmen.** Přesná analýza přes `rust-analyzer` trvá přes čtyři minuty, porovnání jmen tři sekundy. Něco přehlédne, ale nic si nevymyslí: všech 456 nálezů šlo zneveřejnit a projekt se přeložil.
- **`xtask` je samostatný workspace**, aby ho překlad aplikace a její testy nepřekládaly.

## Vzhled a chování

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

## CI a postup

- **Větve se slučují lokálně, ne přes PR.** Čekání na CI zdržovalo. Kontroly pouští git hooky: `checks:commit` před commitem a `checks:merge` před sloučením do `main`.
- **Windows nemá CI ani kód.** Uživatel ho nepoužívá.
- **Linux slouží jen testům.** Klávesy, popisky, titulek okna i cestu výchozího profilu terminálu má z macOS, takže levné testy ověřují to, co uživatel vidí. Skutečné rozdíly systému (konec terminálu, sledování souborů) zůstaly a jsou vyjmenované v `xtask/baseline.txt`.
- **Testy koše, rozpočtu práce a přihlašovacího shellu běží jen na Linuxu.** Koš na macOS patří Finderu a test by do něj házel uživateli soubory.
- **Cache překladu ukládá jen `main`**, a to při změně závislostí a každých šest hodin. Cache z větví by přetekly limit 10 GB a vytlačily tu společnou.
- **UI testy na Linuxu běží na čtyřech strojích, na macOS na jednom.** Strojů s macOS má GitHub málo a čeká se na ně, víc úloh by frontu prodloužilo.
- **`cargo shear` nesmí odebrat `strum`.** Potřebuje ho kód, který vytvoří `strum_macros`, a to nástroj nevidí.
- **Některé PR stály na nesloučených větvích**, aby se nečekalo na CI. Je to výjimka z pravidla, že větev začíná na `origin/main`.
- **PR #20 se sloučil bez CI.** GitHub počítá přeskočené kontroly draftu jako splněné. UI testy se pustily až na `main`. Draft má od té doby jednu kontrolu schválně červenou.
