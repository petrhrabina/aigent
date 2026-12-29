# Kontroly a testy

Kontroly se dělí podle okamžiku, kdy se pouští. Každá skupina je jeden příkaz a skládá se z úloh, které jdou pustit i samostatně.

| Příkaz | Kdy | Kdo ji pouští |
| --- | --- | --- |
| `task checks:commit`, krátce `task checks` | před commitem | git hook `pre-commit` |
| `task checks:merge` | před sloučením větve do `main` | git hook `pre-merge-commit`, nad sloučeným kódem |
| `task checks:build` | před vydáním | člověk, agent jen na jeho výslovný pokyn |

Chybějící nástroje doinstaluje `task repo:setup:tools`.

## Před commitem

Levné a rychlé kontroly. Opraví, co umí, a zbytek vypíše.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:fmt`, `checks:lint:fix` | formát a podezřelý kód, obojí rovnou opraví |
| `checks:lint:structure` | nečtené exporty, kruhy mezi moduly, závislosti na vyšší vrstvě, větve podle systému |
| `checks:spell` | překlepy |
| `checks:lint:deps` | nepoužité závislosti |
| `checks:lint:xtask` | samotný nástroj na kontrolu struktury |
| `checks:check` | jestli jde vše přeložit |
| `test:unit` | logiku funkcí a crates, i testy `properties` s méně vstupy |

## Před sloučením do `main`

Důkladnější kontroly nad sloučeným kódem. Nic nestojí a trvají krátce.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:lint:licenses` | licence a zdroje závislostí, bez sítě |
| `test:doc` | příklady kódu v komentářích |
| `test:property` | co má platit vždy, na tisících náhodných vstupů |

Hook před nimi pustí i všechno z `checks:verify`, tedy překlad a testy z první skupiny.

Testy okna tu teď nejsou. Staré zmizely s Floemem a jsou v tagu `floem-final` jako seznam scénářů (`git show floem-final:crates/lapce/tests/app/tests.rs`). Testy nového okna sem přidá fáze 1 z [plan.md](plan.md).

Git hook se pustí, jen když sloučení dělá vlastní commit. Proto `task repo:setup` zakáže `main` posouvat dopředu (`--no-ff`). Sloučení po konfliktu a přes `--squash` zkontroluje hook `pre-commit`.

## Před vydáním

Obojí předchozí a k tomu:

| Úloha | Co kontroluje | Proč není dřív |
| --- | --- | --- |
| `checks:audit` | bezpečnostní díry závislostí | mění se i bez naší změny |
| `test:coverage` | které řádky žádný test nespustí | je to přehled ke čtení, sám nic neshodí |
| `test:miri` | chyby paměti v `unsafe` kódu | je asi stokrát pomalejší |
| `test:mutants` | samotné testy: rozbije změněné řádky a hlásí ty, u kterých žádný test nespadl | trvá i přes půl hodiny |

Mutace berou řádky změněné od `BASE`, tedy od posledního vydání: `task checks:build BASE=<commit nebo tag>`.

## Kam patří nový test

Vždy do nejlevnější skupiny, která chybu dokáže odhalit.

- **Funkce nebo crate:** `#[test]` do `mod tests` v tom souboru. Když testů přibude na stovky řádků, patří do `tests.rs` vedle.
- **Něco má platit vždy:** `proptest!` do modulu `properties`.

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
| `.rustfmt.toml` | rustfmt |
