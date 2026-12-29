# Kontroly a testy

Kontroly mají tři úrovně. Každá je jeden příkaz a skládá se z úloh, které jdou pustit i samostatně.

| Úroveň | Příkaz | Kdy | Kdo ji pouští |
| --- | --- | --- | --- |
| 1 | `task checks` | průběžně při práci | kdokoli, git hook před každým commitem |
| 2 | `task checks:build` | implementace je hotová | agent, než řekne, že má hotovo |
| 3 | `task checks:release` | před vydáním | člověk, agent jen na jeho výslovný pokyn |

Chybějící nástroje doinstaluje `task repo:setup:tools`.

## Úroveň 1: rychlá kontrola

Trvá sekundy až minuty. Opraví, co umí, a zbytek vypíše.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:fmt`, `checks:lint:fix` | formát a podezřelý kód, obojí rovnou opraví |
| `checks:lint:structure` | nečtené exporty, kruhy mezi moduly, tlačítka bez tooltipu, větve podle systému |
| `checks:spell` | překlepy |
| `checks:lint:deps` | nepoužité závislosti |
| `checks:lint:xtask` | samotný nástroj na kontrolu struktury |
| `checks:check` | jestli jde vše přeložit |
| `test:unit` | logiku funkcí a crates, i testy `snapshots` a `properties` s méně vstupy |

## Úroveň 2: práce je hotová

Úroveň 1 a všechny testy, které nic nestojí a nic neotevírají na obrazovce. Trvá asi čtvrt hodiny.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:audit` | bezpečnostní díry a licence závislostí |
| `test:doc` | příklady kódu v komentářích |
| `test:property` | co má platit vždy, na tisících náhodných vstupů |
| `test:ui` | ovládání celé aplikace bez okna: panely, klávesy, editor, agent |
| `test:visual` | jak celé obrazovky vypadají, tmavé i světlé téma |
| `test:integration` | spolupráci se skutečným bridge a Agent SDK z Builders, jen Claude je náhrada |
| `test:mutants` | samotné testy: rozbije změněné řádky a hlásí ty, u kterých žádný test nespadl |

## Úroveň 3: před vydáním

Na `test:system` a `test:e2e` se příkaz nejdřív zeptá.

| Úloha | Co kontroluje | Proč není níž |
| --- | --- | --- |
| `test:miri` | chyby paměti v `unsafe` kódu | je asi stokrát pomalejší |
| `test:coverage` | které řádky žádný test nespustí | je to přehled ke čtení, sám nic neshodí |
| `test:system` | program `aigent` ve skutečném okně: start, konec, víc oken | **otevírá okna**, i když pod ostatními |
| `test:e2e` | že skutečný Claude odpoví, upraví soubor a pamatuje si vlákno | **čerpá kvótu** |

## Kam patří nový test

Vždy na nejnižší úroveň, která chybu dokáže odhalit.

- **Funkce nebo crate:** `#[test]` do `mod tests` v tom souboru. Když testů přibude na stovky řádků, patří do `tests.rs` vedle.
- **Něco má platit vždy:** `proptest!` do modulu `properties`.
- **Velký výsledek:** `insta::assert_debug_snapshot!` v modulu `snapshots`.
- **Ovládání:** funkce v `crates/lapce/tests/app` a řádek v seznamu `ALL`. Nejlepší je `Test::both`, pustí se bez okna i v něm. Jen bez okna je `headless_only`, jen v okně `window_only`, nad Builders `builders`.
- **Vzhled:** scéna do `visual.rs`. Jen pro celé obrazovky: jednu barvu nebo rozměr ověří obyčejný UI test a nerozbije se při každé změně vzhledu.
- **Skutečný Claude:** scénář do `e2e.rs`. Vždy se zapíše dvakrát, jednou s náhradou (`Test::builders`), aby chybu v samotném testu našel běh zadarmo.

Chyba se nejdřív potvrdí testem, který kvůli ní padá, a teprve pak se opraví.

## Snímky

`task test:visual` porovnává obrázky na pixel. Kreslí se bez grafické karty a písmem, které je součástí Aigentu, takže nezáleží na monitoru ani na písmech v systému. Uložené jsou v `crates/lapce/tests/app/snapshots`.

Když se obrázek liší:

1. Nový leží vedle uloženého jako `.snap.new.png`. Porovnejte je.
2. Změna je chyba: opravte kód.
3. Změna je záměr: přijměte ji přes `task test:snapshot:review` a commitněte nový obrázek.

## Nastavení nástrojů

| Soubor | Nástroj |
| --- | --- |
| `.config/nextest.toml` | nextest, spouští testy |
| `.cargo/mutants.toml` | cargo-mutants, které soubory vynechat |
| `.config/deny.toml` | cargo-deny, známé díry a povolené licence |
| `.config/bacon.toml` | bacon, úlohy pro `task checks:watch` |
| `.config/typos.toml` | typos, česky psané soubory a výjimky |
| `.rustfmt.toml` | rustfmt |

CI pouští úroveň 1 a UI testy na Linuxu a na macOS. Ostatní úlohy v CI nejsou.
