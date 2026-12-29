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
| `sidecar:checks:commit` | typy a testy TypeScriptu v `sidecar/` s pokrytím aspoň 90 % každého souboru, přísnější lint crate `claude-agent` |
| `test:unit` | logiku funkcí a crates, i testy `properties` s méně vstupy a testy `claude-agent` |

## Před sloučením do `main`

Důkladnější kontroly nad sloučeným kódem. Nic nestojí a trvají krátce.

| Úloha | Co kontroluje |
| --- | --- |
| `checks:lint:licenses` | licence a zdroje závislostí, bez sítě |
| `test:doc` | příklady kódu v komentářích |
| `test:property` | co má platit vždy, na tisících náhodných vstupů |
| `sidecar:checks:merge` | testy protokolu proti sestavenému sidecaru, pokrytí crate `claude-agent` aspoň 97 % řádků |

Hook před nimi pustí i všechno z `checks:verify`, tedy překlad a testy z první skupiny.

Testy okna tu teď nejsou. Staré zmizely s Floemem a jsou v tagu `floem-final` jako seznam scénářů (`git show floem-final:crates/lapce/tests/app/tests.rs`). Testy nového okna sem přidá fáze 1 z [plan.md](plan.md).

Git hook se pustí, jen když sloučení dělá vlastní commit. Proto `task repo:setup` zakáže `main` posouvat dopředu (`--no-ff`). Sloučení po konfliktu a přes `--squash` zkontroluje hook `pre-commit`.

## Sidecar

Crate `claude-agent` v sobě nese přeložený program v TypeScriptu. Vyrobí ho `task sidecar:build` (potřebuje Bun) a každá úloha, která překládá workspace, ho spustí před sebou. Když se `sidecar/src` nezměnil, stojí to 30 ms.

- **Bez změny v `sidecar/` se jeho kontroly přeskočí.** Testy crate běží v `test:unit` s ostatními crates, tedy po každé změně v Rustu. Přidají k nim asi 7 s.
- **Hranici mezi commitem a sloučením určil čas** (Apple M3, bez překladu): typy pod 1 s a testy TypeScriptu 11 s patří ke commitu. Testy proti sestavenému programu 12 s a pokrytí crate 15 až 22 s patří ke sloučení. Obojí pouští podruhé testy, které před commitem už prošly, jen jinak.
- **Clauda nahrazuje skript, nebo skutečný Claude Code proti API na localhostu** s falešným klíčem. Na testy tedy musí být Claude Code nainstalovaný, přihlášený ne.
- **`task sidecar:phcs` se pouští ručně.** Balíček `@ph/phcs` je v lokálním registru, hooky na něm nestojí.
- **Placené jsou jen `sidecar:e2e`, `sidecar:chat` a `sidecar:workflow`.** Pouští je uživatel, žádný hook ani agent.

Ostatní úlohy popisuje [sidecar/README.md](../sidecar/README.md#testy).

## Před vydáním

Obojí předchozí a k tomu:

| Úloha | Co kontroluje | Proč není dřív |
| --- | --- | --- |
| `checks:audit` | bezpečnostní díry závislostí | mění se i bez naší změny |
| `test:coverage` | které řádky žádný test nespustí | je to přehled ke čtení, sám nic neshodí |
| `test:miri` | chyby paměti v `unsafe` kódu | je asi stokrát pomalejší |
| `test:mutants` | samotné testy: rozbije změněné řádky a hlásí ty, u kterých žádný test nespadl | trvá i přes půl hodiny |

Mutace berou řádky změněné od `BASE`, tedy od posledního vydání: `task checks:build BASE=<commit nebo tag>`. TypeScript v `sidecar/` rozbíjí `task sidecar:mutants`, na desítky minut a jen ručně.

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
| `sidecar/bunfig.toml` | Bun: formát a pokrytí TypeScriptu |
