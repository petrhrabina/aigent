## Kontrolní seznam: .claude/rules

Projdi ho pro každý soubor zvlášť. Začni prvním bodem, ostatní mají smysl, jen když pravidlo zůstane.

- [ ] Pravidlo neumí ohlídat Clippy, typová kontrola, test, xtask ani hook. Hledej v jejich nastavení i v testech.
  - Když ho už hlídají, smaž ho.
  - Když by ho hlídat uměly, nech ho a v odpovědi navrhni kontrolu: který nástroj a jaké nastavení.
- [ ] `paths` míří na všechny soubory, kterých se pravidlo týká, a na žádné další.
- [ ] `paths: "**/*"` má jen pravidlo, které platí pro každou práci v projektu. Načte se do každé session.
- [ ] Neopakuje komentář, který agent uvidí ve stejném souboru.
- [ ] Jde ověřit, že ho agent dodržel. Říká, co udělat nebo neudělat, ne jaký kód je.
- [ ] Odpovídá kódu a platí i za měsíc.
- [ ] Když je z něj důvod potřeba k rozhodnutí, je uvedený nejvýš jednou krátkou větou.
- [ ] 1 soubor je 1 téma a název souboru ho říká. Dvě pravidla si neodporují.
- [ ] O generované nebo pracovní složce je tu varování, jen když by neznalost způsobila škodu.
- [ ] Popisek každého odkazu říká, co na cíli opravdu je. Stránku nebo soubor si k tomu otevři.
