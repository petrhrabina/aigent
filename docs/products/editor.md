# Editor

Otevřené soubory: psaní, ukládání, změny na disku od jiných programů, barvy syntaxe a velké soubory. Co o kódu ví jazykový server, popisují [Jazykové servery](language-servers.md).

## Ovládání

| Klávesa | Co udělá |
| --- | --- |
| `cmd-s`, `cmd-alt-s` | uloží soubor, všechny soubory |
| `cmd-f`, `cmd-alt-f` | hledá a nahrazuje v souboru |
| `ctrl-g` | skočí na řádek, `120` nebo `120:8` |
| `cmd-d`, `cmd-shift-l` | vybere další výskyt, všechny výskyty |
| `cmd-/` | zakomentuje |
| `alt-up`, `alt-down` | posune řádek, s `shift` ho zkopíruje |
| `cmd-shift-k` | smaže řádek |
| `cmd-alt-[`, `cmd-alt-]` | sbalí a rozbalí blok |
| `f7`, `shift-f7` | další a předchozí změna proti commitu |

- Všechny klávesy jsou v [defaults/keymap.toml](../../defaults/keymap.toml), vzhled, zalamování a automatické uložení v [Nastavení](settings.md).
- **Jazyk a konce řádků** se vybírají ve stavovém řádku. Zvolený jazyk platí do zavření záložky.
- **Odsazení určí soubor**, teprve prázdný soubor tabulka jazyků.

## Ukládání a disk

- **Neuložený je soubor, jehož text je jiný než na disku.** Porovnávají se texty, takže po vrácení všech změn zase neuložený není.
- **Uloží se text z chvíle, kdy o to uživatel řekl.** Co dopsal mezitím, zůstane neuložené. Rozepsané písmeno se vezme tak, jak je vidět.
- **Zapisuje se přímo do souboru**, ne přes dočasný a přejmenování, to by rozbilo odkazy, práva a sledování. Dokud zápis neuspěje, leží vedle kopie, takže pád v půlce práci nevezme.
- **Co smí uložení přepsat, říká původ textu** (`DocumentOrigin`), tedy otisk toho, z čeho text vznikl. Porovná se těsně před zápisem. Čas souboru nestačí, změní ho i přepnutí větve tam a zpět. Použije se s délkou jen u souborů nad 16 MB, aby se při ukládání nečetly.
- **Složka, která mezitím zmizela, se uložením založí znovu.**
- **Konce řádků se srovnají při uložení** podle toho, co má soubor, jako jeden krok zpět. Kit vkládá vždy `\n` a vložený text má konce svoje. Soubor, který má obojí, zůstane, jak je, dokud uživatel jeden druh nevybere.

Když soubor změní jiný program:

- **Bez neuložených úprav se načte sám**, jako obyčejná úprava: kurzor, historie i místo na obrazovce zůstanou.
- **S neuloženými úpravami rozhodne uživatel** v pruhu nad textem: Overwrite, Load from Disk nebo Keep Mine. Pruh nic nezastaví. Keep Mine znamená, že text ode dneška pochází z cizího souboru a další uložení ho přepíše. Když se soubor změní znovu, uložení se zase odmítne.
- **Smazaný soubor s textem se při zavření ptá**, i když v něm nic neuloženého není, protože jeho text už jinde není. Uložení všech souborů ho samo nevrátí, po přepnutí větve by vyrobilo soubory, které v ní nemají být.
- **Událost o změně nenese text**, dokument si ho přečte sám. Text v události by mohl být starší než naše uložení.

Automatické uložení je vypnuté, neformátuje a neuloží soubor, který se mezitím změnil na disku.

## Dokument a jeho kopie

- **Pravdu má text editoru.** Dokument o každé změně vypráví své kopii (`DocumentCopy`), kterou vidí jazykové servery a která se ukládá. Volání nečekají a chodí z vlákna okna, takže se úpravy nepřeházejí.
- **Text pro hledání a git se mění hned** (`buffer::OpenFiles`), uložení jde do fronty.
- **Každý soubor má vlastní vlákno s frontou.** Úpravy, uložení a čtení disku jednoho souboru jdou po sobě a soubory na sebe nečekají. Vlákno skončí se zavřením souboru, napřed ale udělá, co ve frontě bylo.
- **Stejný soubor otevřený víckrát**, třeba přes dvě složky, má víc vláken a jeden zámek podle cesty bez odkazů. Ze dvou uložení naráz druhé najde cizí text a odmítne se.
- **Jedna událost editoru je jedna revize**, i když má víc úprav. Kopie přijme jen revizi o jedna větší a stejnou délku textu, jinak nezmění nic a požádá o celý text.
- **Úpravy z kitu se před odesláním porovnají s texty.** Po mrtvé klávese kit hlásí výměnu celého dokumentu a bez porovnání by po každém `ě` zmizely problémy.
- **Text se mění přes `replace_ranges`, nikdy přes `set_value`.** To smaže historii a o změně neřekne.
- **Rozsahy v textu posouvá každá úprava.** Text připsaný těsně před rozsah nebo za něj do něj nepatří, rozsah se smazaným textem zanikne.
- **Dokument si pamatuje posledních 500 změn**, podle nich posune odpověď serveru o starší verzi. Neznámé číslo zahodí.
- **Dokument žije od prvního ukázání do zavření záložky**, jinak by se přepnutím ztratila historie.

## Velké soubory

| Text | Co platí | Proč |
| --- | --- | --- |
| nad 5 MB | bez barev a bez pomoci jazykového serveru | celý soubor se po úpravě barví znovu, do této meze asi do vteřiny |
| nad 50 MB | jen ke čtení | písmeno by se neukázalo v dalším snímku |
| nad 100 MB | neotevře se | text je v paměti víckrát a hledání by drželo okno |

- Meze platí pro vytížený počítač, protože na něm běží agenti. Důvod je v pruhu nad textem. Měří se text, který se přečetl, ne to, co uživatel připsal. Čísla ověří `cargo run --release -p workbench --example large`.
- **V souboru nad 5 MB první napsané písmeno zavře hledání.** Kit jinak při každém stisku projde celý text. `cmd-f` pokračuje se stejnými slovy.
- **Soubor, který není text v UTF-8, se neotevře.**

## Jazyky a barvy

- **Tabulka jazyků je jen v `language`**: jak se jazyk pozná, komentáře, odsazení, závorky a kde je gramatika. Kit dostane jazyk s prvním souborem. Komentáře jazyků, které kit nezná, dělá `document/src/comments.rs`.
- **Přeložené jsou jen gramatiky běžných jazyků**, v kořenovém `Cargo.toml`. Každá zvětšuje binárku, `diff` a `jsdoc` jsou malé a vkládají se jinam.
- **Ostatní se stáhnou za běhu**, celé vydání najednou, až když ho potřebuje první soubor. Do té doby je soubor bez barev. Po neúspěchu se další soubor zeptá nejdřív za 5 minut a uživateli se to řekne jednou.
- **Vydání je v kódu připnuté i s otisky SHA-256.** Knihovna je kód, který běží v našem procesu, proto se rozbalí jen archiv, se kterým se tahle verze zkoušela. Rozbaluje se do dočasné složky a jméno dostane nakonec, takže přerušené stahování nic nenechá.
- **CSV a TSV mají gramatiku přeloženou v `grammars`**, vydání je nemá.
- **Jména barev z dotazů Helixu se překládají na jména kitu** (`grammars/src/query.rs`). Bez toho by neměly barvu třeba čísla a nadpisy.
- **Vložený jazyk, který není v tabulce, se z dotazu vyškrtne.** Většina dotazů vkládá do komentářů gramatiku pro slova TODO a FIXME a stálo by to čas při každém otevření.

## Co neumí

- zálohu neuložených textů: po pádu nebo násilném ukončení jsou pryč,
- založit soubor a uložit ho pod jiným jménem,
- rozdělit editor ani otevřít jeden soubor ve víc editorech,
- minimapu, přilepené hlavičky, režim Vim a náhled Markdownu.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `document` | otevřené soubory, ukládání, meze velkých souborů |
| `document_view` | editor souboru a upozornění nad ním |
| `buffer` | text souboru a bezpečný zápis |
| `language` | tabulka jazyků |
| `grammars` | gramatiky pro barvy |
| `encoding` | převod pozic mezi UTF-8 a UTF-16 |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
