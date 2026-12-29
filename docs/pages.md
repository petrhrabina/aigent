# Stránky

Stránka ukazuje, co se o workspace ví. Má dva soubory, které napíšeš ty nebo Claude, a data, která zapisují programy a agenti:

- **Schéma** `~/.aigent/schema/<druh>.json` říká, jaký tvar mají data jednoho druhu.
- **Šablona** `~/.aigent/pages/<jméno>.mdx` říká, co z nich stránka ukáže. Jedna šablona platí pro všechny workspaces.
- **Záznamy** jsou v databázi. Ručně se nepíšou.

Okno stránky zatím nenabízí, přibudou v dalším kroku fáze 5 z [plan.md](plan.md).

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

- `threads` zná jen threads, u kterých si Aigent něco pamatuje: nepřečtené, rozepsanou zprávu, volby nebo frontu. Jména nemá, ta drží Claude Code.
- `project` v `threads` je projekt, do kterého thread zařadil uživatel. Thread ve worktree patří k projektu své složky a tady ho nemá.
- `projects` má i archivované projekty.
- `runs` jsou běhy [workflows](workflows.md). `state` je `running`, `done`, `failed` nebo `cancelled`. `started` a `ended` jsou časy v UTC, místní udělá `datetime(started, 'localtime')`.
- Ano a ne je v SQL `1` a `0`. Seznam a objekt je text v JSON, projde ho `json_each`.
- **Vzhled hodnot dělá SQL:** `printf('%,.2f', price)`, `date(day)`, `strftime('%d.%m.%Y', day)`, `iif(active, 'ano', 'ne')`. Sloupec, ve kterém jsou jen čísla, je zarovnaný doprava.

## Psaní textu

- Text je Markdown. Před `<` a `{`, které nic nezačínají, patří zpětné lomítko: `\<`, `\{`. V kódu ne.
- Komentář je `{/* … */}`. Nic jiného ve složených závorkách být nesmí, JavaScript v šabloně není.
- V atributu s uvozovkami `"` se uvozovka píše `&quot;`, nebo se atribut dá do apostrofů. `<` a `>` v něm být můžou.
- Prázdný řádek uvnitř dotazu smí být jen u komponenty, která stojí sama, ne u `Value` ve větě.
- Chyba se ukáže na svém místě s číslem řádku, u dotazu i s jeho textem. Když se MDX nedá přečíst vůbec, je na stránce jen chyba.
