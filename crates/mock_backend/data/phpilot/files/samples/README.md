# Vzorky FIM doplnění

Před a po pro FIM návrhy: deset promptů ve formátu forku Zedu (`crates/edit_prediction/src/fork_fim.rs`, `build_prompt`) a k nim ideální doplnění napsané před prvním během modelu. Běh ukáže, co model a phpilot s promptem udělají, a rozdíl proti ideálu je vidět hned.

Vzorky nejsou test s pass/fail: model je v principu nedeterministický, s `temperature: 0` je výstup většinou stabilní. Nejsou ani součást `task test`: potřebují běžící llama-server.

## Spuštění

```sh
task llm:fim:up            # llama-server s Qwen2.5-Coder 1.5B, když ještě neběží
task llm:samples           # všechny vzorky po jednom
task llm:samples CASE=06   # jen vzorky s „06“ v názvu
```

Prompt jde skutečnou FIM cestou serveru: `PredictService` v procesu CLI a `LlamaServerProvider` na `llamaServer.url`. Cesta vynechá historii editovaného souboru (`FIMPromptService`), pošle stopy Zedu, `llamaServer.maxTokens`, `llamaServer.maxGenerationMs` a `n_indent` a výstup ořízne na hotové řádky bez kódu navíc (`FIMSuggestionService`). Běžící server phpilotu se nevolá.

## Soubory vzorku

| Soubor            | Kdo ho píše | Obsah                                                                                                                                                                                                                                                                                             |
| ----------------- | ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `case.md`         | člověk      | Čím se vzorek liší od ostatních, ideální doplnění a proč, co je přijatelné a co špatné.                                                                                                                                                                                                           |
| `request.snap`    | člověk      | Prompt 1:1, jak ho pošle fork Zedu: `<\|repo_name\|>`, související soubory, `edit_history`, blok souboru s `<\|fim_prefix\|>…<\|fim_suffix\|>…<\|fim_middle\|>`. Okno respektuje rozpočty forku (suffix = zbytek řádku + 10 řádků, prefix do 1 536 tokenů po odečtení suffixu, 3 bajty na token). |
| `expected.snap`   | člověk      | Ideální text vložený na místo kurzoru, 1:1.                                                                                                                                                                                                                                                       |
| `response.snap`   | běh         | Surový výstup modelu (`content` z llama-serveru).                                                                                                                                                                                                                                                 |
| `suggestion.snap` | běh         | Návrh, který phpilot vrátí Zedu.                                                                                                                                                                                                                                                                  |
| `preview.snap`    | běh         | Kód kolem kurzoru s návrhem v `⟦…⟧`, pod ním surový výstup (jen když ho phpilot změnil) a očekávané doplnění.                                                                                                                                                                                     |
| `meta.json`       | běh         | Verdikty, důvod konce, tokeny a časy.                                                                                                                                                                                                                                                             |

`summary.snap` je tabulka posledních běhů všech vzorků.

## Verdikty

Porovnání ignoruje bílé znaky na konci. Prázdné `expected.snap` znamená, že je správně nic nenabídnout: prázdný návrh je `exact`, jakýkoli text `longer`.

| Verdikt     | Význam                                                                   |
| ----------- | ------------------------------------------------------------------------ |
| `exact`     | Stejný text jako `expected.snap`.                                        |
| `prefix`    | Začátek očekávaného, např. první řádek víceřádkového doplnění po střihu. |
| `longer`    | Očekávané a za ním text navíc.                                           |
| `different` | Jiný text.                                                               |
| `empty`     | Jen bílé znaky.                                                          |
| `error`     | Model neodpověděl.                                                       |

Sloupec „návrh“ porovnává `suggestion.snap`, sloupec „výstup modelu“ porovnává `response.snap`.

Časy jsou z llama-serveru (`prompt ms` = zpracování promptu, `výstup ms` = generování) a `celkem ms` je celý průchod `PredictService`. llama-server si zpracované prompty pamatuje: první běh vzorku po startu llama-serveru zpracuje celý prompt (asi 1 ms na token), opakovaný běh téhož promptu jen pár desítek ms. Generování stojí asi 21 ms na token v obou případech.

## Nový vzorek

Adresář `NN-název` s `case.md`, `request.snap` a `expected.snap`. Kód vzorků je syntetický nebo z phpilotu, žádný firemní kód.

## Log ladění

Výchozí stav: střih návrhu na první řádek obsahu, `n_predict` 24, prompt Zedu beze změny, vzorky 01–10. Každá změna zvlášť, nejdřív jen dotčené vzorky, potom všechny po jednom. Časy jsou z opakovaného běhu (prompt v cache llama-serveru), rozhoduje `výstup ms` a `celkem ms`.

| #   | Změna                                                                                                                                                                                                             | Účinek                                                                                                                                                                                                                        | Výsledek         |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------- |
| 0   | Vzorky 11 (argument z historie už rozepsaný, `, $‸`) a 12 (ideál je nic nenabídnout), verdikt pro prázdné `expected.snap`.                                                                                        | Před uvolněním střihu: 11 `exact`, 12 `exact` (prázdný návrh). 11 ukázal, že 06 neselhává na historii samotné.                                                                                                                | ponecháno        |
| 1   | Víceřádkový střih místo prvního řádku (`FIMSuggestionService`): po `n_predict` zmizí nedokončený poslední řádek, řádek, který zavře závorku otevřenou před kurzorem, a řádek, který zopakuje první řádek suffixu. | 08 a 09 `prefix` → `exact`, 05 zůstal `exact`, 04 dostane dva rozumné řádky (`longer`, case.md je bere jako bonus). 12 zůstal prázdný. Latence beze změny.                                                                    | ponecháno        |
| 2   | `n_indent` = odsazení řádku kurzoru: llama-server nevygeneruje řádek s menším odsazením.                                                                                                                          | 05: 24 → 8 tokenů, 573 → 188 ms. 09: 24 → 17–19 tokenů, 572 → ~420 ms, model sám skončí na `],`. Ostatní beze změny.                                                                                                          | ponecháno        |
| 3   | `t_max_predict_ms` (`llamaServer.maxGenerationMs`): po limitu skončí generování na nejbližším konci řádku. Zkoušeno 350 a 300 ms.                                                                                 | 350 ms je na hraně: 04 a 08 jednou skončily na limitu po 17 tokenech, podruhé až na 24 tokenech (~510 ms). 300 ms: 04 a 08 skončí po 16–17 tokenech (~360 ms), 07 po 21 tokenech (~450 ms). Kvalita po střihu stejná.         | ponecháno 300 ms |
| 4   | Vyšší `n_predict` (32–48) spolu s časovým limitem.                                                                                                                                                                | Po změně 3 žádný vzorek nenarazí na 24 tokenů, vyšší strop by jen zvedl nejhorší latenci dlouhého řádku.                                                                                                                      | nezměněno, 24    |
| 5   | Stop na `"\n" + první řádek suffixu`.                                                                                                                                                                             | Stejný účinek už má `n_indent` (05, 09) a střih řádku ze suffixu.                                                                                                                                                             | nezkoušeno       |
| 6   | Explicitní penalizace (`repeat_penalty` 1 apod.).                                                                                                                                                                 | `/props` llama-serveru ukazuje, že výchozí hodnoty jsou už neutrální (`repeat_penalty` 1, `presence_penalty` 0, `frequency_penalty` 0, `dry_multiplier` 0).                                                                   | nezměněno        |
| 7   | 06: hlavička `edit_history.diff` nebo `<cesta>.php.diff` místo `edit_history` (sonda mimo kód).                                                                                                                   | Pravděpodobnost `,` jako prvního tokenu stoupla z 21 % na 37 %, prázdný návrh pořád vyhrál.                                                                                                                                   | zamítnuto        |
| 8   | Historie editovaného souboru vynechaná z promptu (`FIMPromptService`). Sonda ukázala příčinu 06: kontext diffu opakuje starý řádek kurzoru `format($order->shippingPrice));` a model ho zkopíruje.                | 06 `empty` → `exact` (`,` s 92 %). 11 zůstal `exact`, jistota `order` 69 % → 99,8 %. 12 zůstal prázdný, jistota 62 % → 79 %. Stisk klávesy ve vzorku 11: zpracování promptu 282 ms se surovým promptem Zedu, 75 ms po úpravě. | ponecháno        |

Rozptyl: při zatíženém stroji (25+ ms na token místo ~21) skončí 08 na časovém limitu už po druhém řádku a nabídne `if text.is_empty() {` s `return` bez zavírací závorky (`prefix`). Při běžné zátěži je 08 `exact`.

### Souhrn po ladění

| vzorek                         | před      | po        | celkem ms před → po | hodnocení                                                                                                                                  |
| ------------------------------ | --------- | --------- | ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| 01-mid-line-identifier         | exact     | exact     | 119 → 88            | ideální                                                                                                                                    |
| 02-newline-after-brace         | exact     | exact     | 350 → 307           | ideální                                                                                                                                    |
| 03-function-body-from-docblock | different | different | 381 → 302           | špatné: `Math.ceil(text.length / BYTES_PER_TOKEN)` ignoruje docblock, model skončí sám po 14 tokenech; limit 1.5B modelu                   |
| 04-php-method-this             | exact     | longer    | 558 → 372           | dobré: první řádek přesně, navíc `$invoice->markPaid($paidAt);`, case.md ho bere jako bonus                                                |
| 05-related-file-api            | exact     | exact     | 573 → 190           | ideální                                                                                                                                    |
| 06-edit-history-pattern        | empty     | exact     | 31 → 195            | ideální po vynechání historie editovaného souboru                                                                                          |
| 07-next-test                   | different | different | 530 → 444           | přijatelné podle case.md: test na `empty` s jiným názvem, jen první řádek `test("…", () => {`; celý test (~35 tokenů) se do 500 ms nevejde |
| 08-comment-then-code           | prefix    | exact     | 531 → 367           | ideální (při zatížení `prefix`, viz rozptyl)                                                                                               |
| 09-config-next-item            | prefix    | exact     | 572 → 362           | ideální                                                                                                                                    |
| 10-full-window                 | exact     | exact     | 232 → 265           | ideální                                                                                                                                    |
| 11-edit-history-typed-argument | –         | exact     | 1376 → 153          | ideální (první běh před laděním měl studenou cache)                                                                                        |
| 12-nothing-to-add              | –         | exact     | 264 → 29            | ideální, žádný návrh navíc                                                                                                                 |

Doporučení pro fork Zedu (phpilot je obejít neumí): historii editovaného souboru do FIM promptu vůbec neposílat, nebo jen usazené události, a tím nechat blok souboru jako jedinou část promptu, která se mění s každou klávesou; ptát se na predikci i po přesunu kurzoru za editací jinde (spouštěč vzorku 06); `clean_completion` nemá vlastní ořez textu, který opakuje suffix, ten teď dělá phpilot.
