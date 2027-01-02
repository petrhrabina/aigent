# Workflows

Workflow jsou kroky, které jdou za sebou nebo vedle sebe a předávají si data. Je to JSON uložený v databázi a pouští ho engine v aplikaci (crate `workflow`). Skládá se a spouští v okně, JSON níže je to, co okno uloží.

## V okně

1. **Schémata** kroků napiš jako soubory do `~/.aigent/schema`, okno na ně není.
2. **New workflow** v panelu Workflows otevře editor jako záložku. Vyplň jméno a co dostane běh.
3. **Add step** přidá krok a otevře jeho pole. Vyber, co krok bere a co dává. Z kroků, na které může čekat, jdou zaškrtnout jen ty, které se hodí, u ostatních je důvod.
4. **Try it** u kroku `fetch` se opravdu zeptá serveru a ukáže odpověď po částech. **Take as** z části udělá vlastnost výstupu (`pick`). Vstup jde vzít z posledního běhu. Krok agenta stojí peníze, zkusí ho jen běh.
5. **Save** (`cmd-s`) uloží jen workflow, které může proběhnout. Co je špatně, je napsané u svého pole.
6. **Start…** se zeptá na vstup a řekne, ve které složce běh pracuje a kolik může nejvýš stát. Bez potvrzení v tomhle dialogu nic nezačne.
7. **Stránka workflow** ukazuje graf, historii běhů ze všech složek, časy, ceny a nástroje agentů. Klik na krok v grafu ukáže jeho výstup nebo chybu.

- Úprava, kopie a odebrání jsou na stránce workflow vpravo nahoře. Běhy odebraného workflow zůstanou.
- Co formulář neumí, je v něm jako JSON. Nic z toho, co ve workflow bylo, se uložením neztratí.
- Zavření okna a odebrání workspace se napřed zeptá na běžící workflows: co stály, je zaplacené a navázat nejdou.

## Příklad

Workflow dostane číslo úkolu, stáhne ho a Claude v něm najde problémy. Výsledek je záznam druhu `findings`, takže ho ukáže [stránka](pages.md).

```json
{
  "name": "Rozbor úkolu",
  "description": "Najde v zadání nejasná místa",
  "input": "issue_ref",
  "steps": [
    {
      "id": "issue",
      "brick": "fetch",
      "from": ["run"],
      "input": "issue_ref",
      "output": "issue",
      "settings": {
        "url": "https://gitlab.example.com/api/v4/projects/1/issues/{{number}}",
        "headers": { "PRIVATE-TOKEN": { "variable": "GITLAB_TOKEN" } },
        "pick": {
          "title": { "path": "$.title" },
          "text": { "path": "$.description" },
          "labels": { "path": "$.labels[*]", "all": true }
        }
      }
    },
    {
      "id": "analysis",
      "brick": "agent",
      "from": ["issue"],
      "input": "issue",
      "output": "findings",
      "settings": {
        "instructions": "Najdi v úkolu místa, podle kterých nejde začít pracovat.",
        "context": [{ "page": "rules.mdx", "section": "writing" }],
        "model": "sonnet",
        "effort": "medium",
        "max_cost_usd": 0.5
      },
      "record": { "key": "title" }
    }
  ]
}
```

Schéma `issue_ref.json`:

```json
{
  "type": "object",
  "properties": { "number": { "type": "integer", "minimum": 1 } },
  "required": ["number"]
}
```

Schéma `issue.json`:

```json
{
  "type": "object",
  "properties": {
    "title": { "type": "string" },
    "text": { "type": "string" },
    "labels": { "type": "array", "items": { "type": "string" } }
  },
  "required": ["title", "text", "labels"]
}
```

Schéma `findings.json`:

```json
{
  "type": "object",
  "properties": {
    "title": { "type": "string", "description": "Název úkolu" },
    "findings": { "type": "array", "items": { "type": "string" } }
  },
  "required": ["title", "findings"]
}
```

Šablona `rules.mdx`:

```mdx
<Section title="Jak psát zadání" id="writing">

Zadání říká, co má být jinak a jak se to pozná.

</Section>
```

## Příklad se stránkou projektu

Code review, které ví, co má změna splnit. Stránku si uživatel vybere před spuštěním, třeba `About the project` projektu, na kterém pracuje. Běh pracuje ve složce záložky, takže ve worktree zkontroluje jeho změny.

```json
{
  "name": "Code review",
  "description": "Porovná změny ve složce se zadáním na stránce",
  "input": "review_request",
  "steps": [
    {
      "id": "review",
      "brick": "agent",
      "from": ["run"],
      "input": "review_request",
      "output": "findings",
      "settings": {
        "instructions": "Zjisti přes git, co se ve složce změnilo proti větvi main. Vypiš, co neodpovídá zadání na stránce.",
        "context": [{ "page": "rules.mdx" }],
        "model": "opus",
        "folder": true,
        "tools": ["Read", "Grep", "Glob", "Bash"],
        "max_cost_usd": 2
      },
      "record": { "key": "title" }
    }
  ]
}
```

Schéma `review_request.json`:

```json
{
  "type": "object",
  "properties": {
    "page": { "type": "string", "format": "page", "description": "Zadání, podle kterého se kontroluje" },
    "note": { "type": "string", "description": "Na co se hlavně podívat" }
  },
  "required": ["page"]
}
```

## Stránka jako vstup

Vlastnost `{ "type": "string", "format": "page" }` ve schématu vstupu běhu je stránka. Formulář před spuštěním nabídne stránky workspace i všech nearchivovaných projektů a umí v nich hledat.

- **Hodnota je jméno stránky**, stejné jako ho vidí Claude v threadech: `testing.mdx`, nebo `projects/Invoice export/project.mdx`. Ve jméně projektu se `/` píše `%2F` a `%` píše `%25`.
- **Agent dostane jméno i celý text** v Markdownu, pokud si tu vlastnost bere do svého vstupu. Krok `fetch` dostane jen jméno.
- **Text se vezme jednou, na začátku běhu,** a uloží se s ním. Co se na stránce změní potom, běh neovlivní.
- **Běh nezačne a nic nestojí,** když stránka chybí, je v ní chyba nebo mají stránky jednoho běhu dohromady přes 200 000 znaků. Zkrácená stránka by agenta mátla.
- Nepovinná stránka může chybět. S `default` se použije ta, když uživatel nevybere jinou.
- Stránka může být i v seznamu a uvnitř objektu. Uvnitř `anyOf`, `oneOf` a podobných být nemůže, a ve výstupu kroku také ne: takové workflow nejde uložit.

## Krok

| Pole | Co říká |
| --- | --- |
| `id` | jméno kroku: malá písmena bez diakritiky, číslice, `_` a `-` |
| `brick` | druh kroku, `agent` nebo `fetch` |
| `settings` | nastavení podle druhu |
| `from` | kroky, na které čeká a ze kterých bere vstup. `run` je vstup celého běhu |
| `input` | schéma vstupu. Bez něj krok na ostatní jen čeká |
| `output` | schéma výstupu |
| `record` | výstup se uloží jako záznam druhu `output`. `key` je vlastnost, podle které se příště přepíše, bez ní přibude pokaždé nový |

- Schémata jsou soubory v `~/.aigent/schema`, stejná jako pro [stránky](pages.md#schéma).
- Kroky, které na sebe nečekají, běží zároveň, nejvýš čtyři.
- Vstup se složí z výstupů kroků ve `from` podle jmen vlastností.

## Co se kontroluje

Workflow, které nemůže proběhnout, nejde uložit. Chyba řekne krok a pole. Znovu se zkontroluje při každém spuštění, protože schémata a stránky se mohly změnit.

- **Povinná vlastnost vstupu** musí být povinná i ve výstupu právě jednoho kroku z `from` a mít stejný typ. Celé číslo smí tam, kde se čeká číslo. Nepovinná chybět může, ale když ji krok má, typ musí sedět také.
- **Porovnává se** `type`, `properties`, `required`, `items`, `additionalProperties`, `enum` a `const`, i uvnitř objektů a seznamů a přes `$ref` uvnitř souboru.
- **Neporovnávají se meze** jako `minimum`, `pattern` nebo `format`, kromě `"format": "page"`: stránku má jen vstup běhu, text z jiného kroku jí není. Podle celého schématu se vstup zkontroluje, než krok začne, a výstup, když skončí.
- **Odmítne se, co není jasné:** `anyOf`, `oneOf`, `allOf`, `not`, `if`, `patternProperties`, `prefixItems` a další, schéma bez typu a `$ref`, který vede sám do sebe. Vadí jen ve vlastnosti, kterou vstup bere.

## Brick `agent`

Jeden dotaz na Clauda. Odpověď má tvar výstupu.

| Nastavení | Co říká | Výchozí |
| --- | --- | --- |
| `instructions` | co má udělat. Vstup a stránky dostane pod nimi | povinné |
| `model` | `haiku`, `sonnet`, `opus` nebo celé jméno | povinné |
| `effort` | `low`, `medium`, `high`, `xhigh`, `max` | podle modelu |
| `context` | stránky podle jména, `section` je `id` sekce. Stránka projektu je `projects/<projekt>/<stránka>.mdx` | nic |
| `folder` | pracuje ve složce, ze které se běh spustil | `false` |
| `tools` | nástroje, které smí použít: `Read`, `Grep`, `Glob`, `Edit`, `Write`, `Bash`, `WebFetch`, `WebSearch` | žádné |
| `max_cost_usd` | nejvyšší cena kroku | 1 |
| `max_turns` | kolikrát se smí model zeptat | 30 |
| `minutes` | nejdelší čas | 15 |

- Stránky z `context` se čtou, když krok začíná, takže v nich je i to, co zapsaly kroky před ním. Chyba ve stránce krok zastaví dřív, než něco stojí.
- Zápis `projects/<stránka>.mdx` bez projektu platil, dokud měl běh projekt. Takové workflow jde otevřít, ale ne uložit ani spustit, dokud se projekt nedoplní.
- Nastavení počítače, `CLAUDE.md` ani MCP servery nečte, ani nástroje na čtení stránek nemá. Na nic se neptá, co nemá dovolené, neudělá.
- `Edit` a `Write` mění soubory jen ve složce. `Bash` může všechno, co uživatel.
- Cena je i u kroku, který selhal nebo ho někdo zastavil. Chybí jen, když ji Claude nestihl říct, třeba když spadl.
- Claude Code hlídá cenu mezi dotazy, poslední dotaz ji tedy může o něco překročit.

## Brick `fetch`

| Nastavení | Co říká | Výchozí |
| --- | --- | --- |
| `url` | `{{jméno}}` je vlastnost vstupu. Server ze vstupu být nesmí | povinné |
| `method` | `GET`, `POST`, `PUT`, `PATCH`, `DELETE` | `GET` |
| `headers` | text, nebo `{ "variable": "JMÉNO", "prefix": "Bearer " }` | žádné |
| `body` | JSON, v textech jde použít `{{jméno}}` | nic |
| `seconds` | nejdelší čas | 30 |
| `max_bytes` | největší odpověď | 1 MiB |
| `pick` | vlastnost výstupu → kde v odpovědi je | celá odpověď |

- V `pick` je `path` ([JSONPath](https://www.rfc-editor.org/rfc/rfc9535)) nebo `regex`, ze kterého se vezme první skupina. S `all` je to seznam všech nálezů, bez něj první.
- **Tajemství patří do proměnné prostředí** a hlavička říká jen její jméno. Hodnota není v databázi, v souborech ani v logu, a když ji server pošle zpátky, nahradí se `•••`. Jde jen přes `https` a jen na server z `url`. Hlavička, která vypadá jako tajemství (`Authorization`, `…-Token`), se s hodnotou přímo ve workflow neuloží.
- Krok jde zkusit, i když ještě není hotový. Ukáže celou odpověď, aby šlo vybrat její části.

## Běh

- **Workflow patří repozitáři a běh pracuje ve složce záložky,** ze které se spustí: v hlavní, nebo ve worktree. Projekt běh nemá a jeho záznamy jsou celého workspace.
- **Po první chybě už žádný další krok nezačne.** Co běží, doběhne, a na běhu je vidět, který krok selhal a proč. Běh nejde navázat, další kroky by se platily zbytečně.
- **Každý krok stojí nejvýš jednou.** Nic se neopakuje samo, takže nejvyšší cena běhu je součet `max_cost_usd` jeho agentů. Když workflow mezitím někdo zdražil nad cenu, se kterou jsi souhlasil, běh nezačne. Totéž workflow nejde ve stejné složce pustit podruhé, dokud běží. Ve dvou složkách může běžet zároveň.
- **Zastavený běh** už nic nezačne a řekne, co stál do té chvíle.
- **Když Aigent skončí, běh skončí s ním** a po startu je u něj napsáno proč. Sám nikdy nepokračuje.
- Stav se ukládá po každém kroku. Přehled běhů si můžeš udělat jako [stránku](pages.md#dotazy) nad pohledem `runs`.
- Co agent psal, je v `~/.aigent/runs/<běh>/<krok>.jsonl`. Po 30 dnech od konce běhu to Aigent při startu smaže. Výstupy, chyby a cena zůstanou v databázi.
