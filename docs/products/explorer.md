# Explorer

Strom souborů složky, nad kterou pracují nástroje: hlavní složky workspace, nebo vybraného worktree.

- **Otevře se** v levém panelu nebo klávesou `cmd-shift-e`. Složky jsou první a čísla ve jménech se řadí podle hodnoty.
- **Hledání nad stromem** najde soubory podle písmen cesty, nejvýš 200 nejlepších. Má stejná pravidla jako [hledání podle jména](search.md#soubory-podle-jména).
- **Ve stromu není**, co odpovídá nastavení `files.left_out`. Soubory, které ignoruje git, v něm jsou.
- **Obsah složky se čte při jejím prvním rozbalení.** Po změně na disku se znovu načtou jen rozbalené složky, ostatní až při dalším rozbalení.

## Sledování změn

- **Sleduje se jen složka, nad kterou pracují nástroje**, a to hned, ne až při otevření stromu. Jinak by bez otevřeného exploreru zastaral seznam souborů v paletě.
- **Začátek sledování se hlásí jako změna.** Co kdo přečetl dřív, mohlo zastarat.
- **Novinka je jen to, že soubor přibyl, zmizel nebo má jiné jméno.** Zápis do souboru strom nemění.
- **Kopie, kterou vedle souboru dělá ukládání,** se hlásí až po 500 ms. Do té doby obvykle zmizí a strom se nečte zbytečně.

## Co neumí

Založit, přejmenovat, přesunout ani smazat soubor.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `explorer` | čtení složek a sledování změn |
| `sidebar` | kreslení stromu |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
