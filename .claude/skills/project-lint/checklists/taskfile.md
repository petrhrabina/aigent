## Kontrolní seznam: Taskfile

Klíče a funkce šablon nehádej, najdi je v [přehledu dokumentace Task](https://taskfile.dev/llms.txt). Kde se od ní liší
nálezy skriptu nebo tento seznam, platí skript a tento seznam.

Úlohy ani `task --dry` nespouštěj: i zkouška spustí `sh`, `status`, `preconditions` a `if`. Skript je zkouší bezpečně.

### Rozdělení do souborů

- [ ] V kořenovém Taskfile jsou jen úlohy, které potřebuje většina sessions: spuštění, překlad a běžná kontrola.
- [ ] Ostatní úlohy jsou podle tématu ve vložených souborech.
  - Přesunem dostane úloha jmenný prostor. Oprav i všechna volání v CI, v hoocích a v dokumentech.
- [ ] Jmenný prostor v `includes` říká téma souboru, aby ho šlo najít bez dalšího popisu.
- [ ] V kořeni nezůstaly `vars` ani interní úlohy, které používá jen jeden vložený soubor.

### Popisy

- [ ] `desc` říká technicky, co úloha udělá: `Spustí testy 1 crate`. Ověř to ve spouštěném skriptu.
- [ ] `summary` veřejné úlohy říká, proč se volá zvenčí, a co k tomu je potřeba vědět: argumenty, omezení, příprava.
  - Správně: `Samostatně spustitelný benchmark.` a na dalším řádku `Hlídá limit pro start a načtení.`
- [ ] `summary` interní úlohy vysvětluje jen to, co není vidět z názvu a příkazu. Jinak ho nemá.
- [ ] Důsledky, které nejsou zřejmé, jsou v `desc` nebo `summary`: nasazení, přepis vzorů, skutečná data.
- [ ] Co se do `summary` nevešlo, vypíše sám skript při spuštění nebo při chybě.
- [ ] Důležité ze smazaných komentářů je v `desc` nebo `summary` jejich úlohy: omezení, důsledek, nezřejmý důvod.
  - Nic z toho není v `echo` ani v názvu proměnné. Co je vidět z příkazu, nepřenášej.
- [ ] `internal: true` má jen úloha, kterou zvenčí nic nespouští: člověk, CI, hook ani jiný skript.

### Skládání

- [ ] Úlohy sidecaru jsou v jeho Taskfile a hlavní ho vkládá. Žádná neopakuje skript z `package.json`.
- [ ] Úlohy pro samostatné spuštění se skládají z interních. Každý krok je zapsaný jednou a rozdíly jdou přes `vars`.
- [ ] Žádný krok není podruhé zapsaný jinými příkazy. Skript najde jen shodu začátku příkazu.
- [ ] Interní úloha má název podle toho, co dělá, ne podle toho, kdo ji volá.

### Pořadí a souběh

- [ ] Úlohy v `deps` smí běžet současně a v libovolném pořadí. Kde na pořadí záleží, jsou jako `- task:` v `cmds`.
- [ ] Nezávislé kontroly nečekají jedna na druhou.
  - `failfast: true` je tam, kde chyba jedné dělá ostatní zbytečnými.
- [ ] `defer` je hned za přípravou, kterou uklízí. Platí obrácené pořadí a spustí se i po chybě.

### Přeskočení a podmínky

- [ ] `sources` a `generates` obsahují všechno, co má na výsledek vliv. Rychlá úloha je nemá.
- [ ] `status` znamená „není co dělat“, `preconditions` „nesmí běžet“ a `if` „tiše přeskoč“.
- [ ] Nevratná úloha má `prompt`.
- [ ] `requires` hlídá povinné vstupy a pro pevný seznam hodnot má `enum`, protože prázdný text projde.
- [ ] Příkazy fungují na všech systémech, kde se projekt vyvíjí. Ostatní mají `platforms`.

### Proměnné a sdílení

- [ ] Hodnota pro víc úloh je v globálních `vars`, hodnota pro 1 úlohu u ní.
- [ ] Vložený Taskfile dovolí své proměnné přepsat přes `default` a jejich názvy se nekříží s ostatními.
- [ ] Žádný příkaz nevypisuje tajný údaj. `secret: true` skrývá jen log Task, ne výstup příkazu.

### Jednoduchost

- [ ] Úlohy a proměnné, které skript smazal, opravdu nikdo nepotřeboval. Překlep v názvu oprav a vrať je.
- [ ] Každý příkaz používá nejjednodušší zápis, který Task má, a nic navíc.
- [ ] Skutečný program je ve skriptu v TypeScriptu nebo v Rustu, ne v YAML.
- [ ] Žádná úloha není vymyšlená ani mrtvá. Příkazy odpovídají skriptům, crates a CI.
- [ ] Názvy úloh, proměnné z příkazové řádky a pořadí zůstaly stejné. Změnu chování napiš do odpovědi.
- [ ] Popis změněné úlohy jsi ověřil přes `task --summary <úloha>`.
- [ ] Úlohy, které skript nemohl posoudit, mají v šablonách správné názvy proměnných a funkcí.
