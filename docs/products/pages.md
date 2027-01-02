# Stránky

Stránka ukazuje, co se o workspace ví. Má dva soubory, které napíšeš ty nebo Claude, a data, která zapisují programy a agenti:

- **Schéma** `~/.aigent/schema/<druh>.json` říká, jaký tvar mají data jednoho druhu.
- **Šablona** `~/.aigent/pages/<jméno>.mdx` říká, co z nich stránka ukáže. Jedna šablona platí pro všechny workspaces.
- **Šablona projektu** je v `~/.aigent/pages/projects/<jméno>.mdx` a platí pro všechny projekty.
- **Záznamy** jsou v databázi. Ručně se nepíšou.

Složky uvnitř `pages/` i `pages/projects/` jsou složky i ve stromu stránek. Soubory a složky, které začínají tečkou, se nečtou.

## V okně

- Panel Pages je jeden strom: stránky workspace a pod nimi projekty, každý jako složka se svými stránkami. Archivované projekty ukáže tlačítko u nadpisu Projects.
- Worktrees mají stránky společné s repozitářem.
- Řadí se podle `order`, bez něj až za ostatními podle jména. Složka je tam, kde její první stránka.
- **Změna šablony, schématu i záznamu se ukáže sama.** Otevřená stránka drží místo i to, co je v ní rozbalené. Co závisí na čase (`date('now')`), se samo nezmění.
- Co je špatně se schématem, řekne oznámení, jednou. Chyba v šabloně je na její stránce.

## Výchozí stránky

Do prázdné `pages/` přidá Aigent při prvním startu dvě: `workspace.mdx`, přehled projektů a nepřečtených threads, a `decisions.mdx`, ukázku nad schématem `schema/decision.json`. Do prázdné `pages/projects/` přidá `project.mdx` se jménem a popisem projektu. Ukázka se nabídne s prvním záznamem. Soubor, který už existuje, Aigent nepřepíše, a smazané stránky nevrátí.

## Příklad

Schéma `price_list.json`:

```json
{
  "type": "object",
  "properties": {
    "name": { "type": "string" },
    "price": { "type": "number" },
    "active": { "type": "boolean" }
  },
  "required": ["name", "price"]
}
```

Šablona `price_list.mdx`:

```mdx
---
title: Ceník
icon: receipt
order: 30
---

<Section title="Co prodáváme">
  <Table query="select name as [Zboží],
                       printf('%,.2f Kč', price) as [Cena],
                       iif(active, 'ano', 'ne') as [V nabídce]
                from price_list
                where workspace = :workspace
                order by name" />

  Celkem **<Value query="select count(*) from price_list
                         where workspace = :workspace" />** položek.
</Section>
```

V okně z ní bude tabulka, agent dostane tentýž obsah jako Markdown:

```md
# Ceník

## Co prodáváme

| Zboží | Cena | V nabídce |
| --- | --- | --- |
| Chleba | 1,050.00 Kč | ne |
| Jablka | 39.90 Kč | ano |

Celkem **2** položek.
```

## Nástroje pro Clauda

Každý thread má tři nástroje. Stránku vyhodnotí ve chvíli, kdy je Claude zavolá, pro repozitář threadu a všechny jeho nearchivované projekty. Jen čtou, takže se na ně Claude neptá.

| Nástroj | Co vrátí |
| --- | --- |
| `list_pages` | jména a titulky stránek workspace, nejvýš 200, a všech projektů, dohromady také nejvýš 200 |
| `read_page` | stránku jako Markdown, s `section` jen jednu část, s `from_line` od daného řádku |
| `search_pages` | stránky, které mají v titulku nebo textu všechna slova, nejvýš 20, a u každé 3 řádky |

- Stránka projektu se jmenuje `projects/<projekt>/<stránka>.mdx`, třeba `projects/Invoice export/project.mdx`. Ve jméně projektu se `/` píše `%2F` a `%` píše `%25`. Stejná jména mají stránky ve [workflows](workflows.md#stránka-jako-vstup).
- Jedna odpověď má nejvýš 30 tisíc znaků. Na konci zkrácené stojí, kolik toho zbývá a jak číst dál. Z tabulky dostane Claude nejvýš 200 řádků.
- Část stránky se hledá podle nadpisu v Markdownu, takže jde přečíst i část textu, který žádnou `Section` nemá.
- Povolené jsou jménem, ne vzorem `mcp__host__*`. Ten by pustil i nástroj, který přibude.

## Schéma

- Je to běžné JSON Schema. Kořen má `"type": "object"` a `"properties"`, každá vlastnost je sloupec. `$ref` smí jen dovnitř téhož souboru.
- Jméno souboru je jméno druhu a píše se do SQL: malá písmena bez diakritiky, číslice a podtržítka, na začátku písmeno. Jména tabulek aplikace a slova SQL (`order`) nejdou.
- Vlastnost se může jmenovat jakkoli, jen ne `workspace`, `project` a `key`. SQL nerozlišuje velká a malá písmena. Jméno s mezerou nebo pomlčkou patří v dotazu do hranatých závorek: `[unit price]`.
- **Záznam, který schématu neodpovídá, se nezapíše**, ani nic z toho, co se zapisovalo s ním.
- **Změna schématu nic nesmaže.** Aplikace řekne, kolik starých záznamů novému neodpovídá, a ty zůstanou, jak jsou. Rozbité schéma nahradí poslední dobré. Po smazání souboru záznamy čekají, až se vrátí.

## Komponenty

| Komponenta | Atributy | Co ukáže |
| --- | --- | --- |
| `Section` | `title`, nepovinné `id` | nadpis a obsah. Podle `id` ji dostane agent ve [workflow](workflows.md) |
| `Table` | `query` | řádky dotazu, nejvýš 5000 |
| `List` | `query`, slovo `ordered` pro číslování | řádek je položka, sloupce jdou za sebou, nejvýš 200 |
| `Value` | `query` | první sloupec prvního řádku, i uprostřed věty, prázdná hodnota je „–“ |
| `Details` | `title`, slovo `open` pro rozbalené | obsah, který se rozbalí kliknutím |

- `Section` a `Details` mají obsah, ostatní se píšou `<Table … />`. V řádku textu, v seznamu a v tabulce Markdownu smí být jen `Value`.
- **Sekce se skryje, když všechny její dotazy nic nevrátí.** Prázdná hodnota (`null`, tedy i součet z ničeho) je nic, nula ne. Sekce bez dotazu a sekce s chybou je vidět vždy.
- **Stránka se nenabídne, když má skryté všechny sekce** a mimo ně nic. Cokoli mimo sekce, i nadpis, ji drží v nabídce.
- Hlavička mezi `---` má `title`, `icon` a `order`. Všechno je nepovinné.

## Dotazy

- Dotaz je jeden `select`, může začínat `with`. Nic nezmění a po 2 sekundách se zastaví.
- `:workspace` je workspace, pro který se stránka kreslí. Bez podmínky na něj uvidíš záznamy všech. `:project` mají jen stránky projektu.
- Číst jdou jen tyhle pohledy. Sloupce jim můžou přibýt, nezmizí:

| Pohled | Sloupce |
| --- | --- |
| každé schéma | `workspace`, `project`, `key` a jeden na každou vlastnost |
| `workspaces` | `id`, `name`, `cwd`, `position` |
| `projects` | `id`, `workspace`, `name`, `description`, `archived` |
| `threads` | `id`, `workspace`, `project`, `cwd`, `unread` |
| `runs` | `id`, `workflow`, `workspace`, `project`, `name`, `state`, `started`, `ended`, `cost_usd` |

- `threads` zná jen threads, u kterých si Aigent něco pamatuje: ty, které v něm něco dělaly, a nepřečtené, rozepsané nebo s volbami. Jména nemá, ta drží Claude Code.
- `project` v `threads` mají jen threads, které do projektu zařadil uživatel ve starší verzi.
- `workspaces` jsou repozitáře, worktree v nich není. Threads z worktree jsou u repozitáře a poznají se podle `cwd`.
- `projects` má i archivované projekty.
- `runs` jsou běhy [workflows](workflows.md). `state` je `running`, `done`, `failed` nebo `cancelled`. `started` a `ended` jsou časy v UTC, místní udělá `datetime(started, 'localtime')`. `project` mají jen běhy z doby, kdy běh ještě projekt měl.
- Ano a ne je v SQL `1` a `0`. Seznam a objekt je text v JSON, projde ho `json_each`.
- **Vzhled hodnot dělá SQL:** `printf('%,.2f', price)`, `date(day)`, `strftime('%d.%m.%Y', day)`, `iif(active, 'ano', 'ne')`. Sloupec, ve kterém jsou jen čísla, je zarovnaný doprava.

## Psaní textu

- Text je Markdown. Před `<` a `{`, které nic nezačínají, patří zpětné lomítko: `\<`, `\{`. V kódu ne.
- Komentář je `{/* … */}`. Nic jiného ve složených závorkách být nesmí, JavaScript v šabloně není.
- V atributu s uvozovkami `"` se uvozovka píše `&quot;`, nebo se atribut dá do apostrofů. `<` a `>` v něm být můžou.
- Prázdný řádek uvnitř dotazu smí být jen u komponenty, která stojí sama, ne u `Value` ve větě.
- **Odkaz** vede podle cesty: `[Ceník](price_list.mdx)` na stránku ve stejné složce, `../price_list.mdx` ze stránky projektu na stránku workspace, `[kód](src/main.rs:12)` na soubor a řádek ve složce, nad kterou okno pracuje. Ze stránky workspace na stránku projektu odkázat nejde.
- **Diagram** je blok kódu ` ```mermaid `, **vzorec** je mezi `$$`. Mezi jedním `$` jde jen vzorec bez složených závorek.
- Chyba se ukáže na svém místě s číslem řádku, u dotazu i s jeho textem. Když se MDX nedá přečíst vůbec, je na stránce jen chyba.

## Jak to funguje uvnitř

### Šablona

- **Strom z MDX dělá crate `markdown` a prochází ho náš kód** (`page`). `TextView` kreslí jen text mezi komponentami, protože jeho plugin dostane jeden uzel a tabulku uvnitř `Section` by nenakreslil.
- **Z jednoho vyhodnocení vzniká stránka jako data** (`page::Content`). Okno z nich kreslí, agent dostane Markdown. Soubory Markdownu se nikam neukládají, agent čte vždy aktuální data.
- **Hodnoty se do textu vkládají ochráněné zpětnými lomítky.** Data píšou agenti a nadpis nebo značka v nich nesmí změnit stránku. Lomítko je jen tam, kde by znak něco znamenal.
- **Atributy vlastní řádek nemají**, chyba proto ukazuje na začátek komponenty.
- **Hlavička se přečte i ze šablony, jejíž zbytek je rozbitý**, takže v seznamu drží jméno a místo. Neznámý klíč v ní je chyba.
- **Id stránky je cesta souboru i s `.mdx`.** Stránka `guides.mdx` a složka `guides` by jinak měly ve stromu stejné id.

### Data

- **Záznamy zapisují jen programy a strukturovaný výstup agenta**, nikdy agent ručně. V databázi jsou jako text JSON.
- **Dva záznamy se stejným klíčem v jednom zápisu se odmítnou**, druhý by potichu přepsal první.
- **Záznamy odebraného workspace čekají na nový nad stejnou složkou.**
- **Co smí dotaz, hlídá SQLite, text SQL se neposuzuje:** spojení jen pro čtení, `authorizer` s výčtem povoleného, jeden příkaz, 2 s a 16 MB na řádky.
- **Soukromé sloupce drží ještě výčet sloupců**, třeba koncept, frontu a volby threadu. Samotné pohledy nestačí: `with threads as (select draft …)` si vypůjčí jméno pohledu.

### Co se znovu vyhodnotí

- **Databáze hlásí změnu jménem pohledu** a `LocalPages` si u každé stránky pamatuje, které pohledy četla. Oknu pošle jen stránku, kterou někdo četl, a jen jednou do dalšího čtení. Uložení konceptu se nehlásí, žádná stránka ho nevidí.
- **Změny se sbírají 100 ms**, agent zapisuje mnoho záznamů naráz.
- **Jestli se stránka nabídne, zjišťuje `EXISTS` nad dotazy jejích sekcí** a odpověď se pamatuje do změny těch pohledů. Nad mnoha záznamy by se jinak seznam stránek skládal vteřiny.
- **Výchozí stránky se přidají jednou za život databáze.** Ukázka se nepřidá, když má uživatel vlastní schéma `decision`.

## Co neumí

Graf, strom, tlačítka s akcemi, fulltextový index a editor šablon.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `page` | šablony a jejich obsah |
| `page_view` | kreslení stránky |
| `record` | záznamy a jejich schémata |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
