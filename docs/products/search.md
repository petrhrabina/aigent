# Hledání

Hledání textu v souborech a souborů podle jména, vždy ve složce, nad kterou pracují nástroje.

| Kde | Co hledá |
| --- | --- |
| panel Search (`cmd-shift-f`) | text, s přepínači pro velikost písmen, celá slova a regulární výraz |
| paleta s předponou `#` | text |
| paleta bez předpony (`cmd-p`) | soubory podle písmen cesty, `main.rs:12:5` skočí na místo |

- **`cmd-shift-f` hledá označený text doslova**, vypne tedy regulární výraz. Označení přes víc řádků se nebere, hledá se po řádcích.
- **Po změně souborů se hledání samo neopakuje**, zopakuje ho Enter v poli.

## V čem se hledá

- **V tom, co zná git, a ve skrytých souborech.** Vynechá se, co git ignoruje, co odpovídá `files.left_out`, soubory nad 20 MB a ty, které nejsou text v UTF-8: editor je neotevře. Panel to říká, jen když nic nenašel.
- **Pravidla `.gitignore` nad složkou platí jen uvnitř repozitáře.** Jinak by soubor v domovské složce schoval celý projekt.
- **V otevřeném souboru se hledá v textu editoru**, i neuloženém.

## Jak běží hledání textu

- **Hledá jedno vlákno a soubory bere podle jména.** Pořadí je tak pokaždé stejné a seznam se pod rukou nepřeskupuje.
- **První nález jde hned, další po 50 ms.** Staré výsledky zůstanou, dokud nepřijdou první nové, jinak by seznam při psaní blikal.
- **Hledání končí po 10 tisících shodách** a panel řekne, že je jich víc. Z řádku nad 200 bajtů přijdou jen části kolem shod, aby panel nedostal celý minifikovaný soubor.
- **Hledání, které nikdo nevidí, se zastaví** a s dalším otevřením panelu začne znovu. Doběhnuté zůstane.
- **Číslo hledání dává okno a roste v celé aplikaci.** Zrušení tak může předběhnout start a nezáleží na pořadí, v jakém zprávy z vláken dojdou.
- **Chybný regulární výraz je konec hledání, ne chyba volání.** Rozepsaný výraz je chybný skoro vždy a deník problémů by se jimi plnil. Důvod je pod polem.
- **Co uživatel hledá, není v logu ani v deníku problémů**, ani z Exploreru. Zapisují se jen přepínače a počty.

## Soubory podle jména

- **`Searcher` dává seznam všech cest**, jména se porovnávají na pozadí po každém písmenu. Seznam se načte jednou a po změně souborů ho obnoví otevřená paleta, zavřená až při dalším otevření.
- **Platí stejná pravidla jako pro text**, jen bez velikosti a obsahu.
- **Prázdná paleta začíná souborem, který byl vidět před tímhle**, takže `cmd-p` a Enter přepíná mezi dvěma. Pod otevřenými záložkami jsou zavřené soubory z tohoto běhu.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `search` | hledání textu a jmen |
| `search_view` | panel hledání |
| `fuzzy` | jak dobře slovo odpovídá textu |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
