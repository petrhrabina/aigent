# Git

Změny ve složce, nad kterou pracují nástroje: příprava a commit, zahození změn a diff proti poslednímu commitu.

## Panel Changes

Otevře ho `ctrl-shift-g`.

- **Zaškrtnutí je index gitu.** Co uživatel připravil v terminálu, je v panelu zaškrtnuté a commit to vezme. Soubor změněný po zaškrtnutí je zaškrtnutý napůl a kliknutí vezme zbytek.
- **Commit bere text ze zaškrtnutí, ne z editoru.** Když je soubor neuložený, panel to řekne.
- **Konflikt** jde připravit, až v souboru nejsou značky. Rozdělaný merge, rebase, cherry-pick, revert a commit mimo větev ohlásí panel nad tlačítkem.
- **Zahození** vrátí soubory k poslednímu commitu. Co se zahodí, jde napřed do koše macOS jako jedna složka se všemi verzemi, i s tou, která byla jen připravená. Když se to nepovede, nezahodí se nic. Neuložený text zůstane v editoru.
- **Přejmenovaný soubor** je jedna změna, když je přejmenování připravené do commitu. Jinak je vidět jako smazaný a nový.
- **Počty řádků** chybí u binárních souborů, u souborů nad 4 MB a když je změněných souborů víc než 2000, protože se počítají po každém uložení.

## Diff

- Diff jednoho souboru nebo všech změn pod sebou je záložka. Starý a nový text jsou vedle sebe, nebo pod sebou, a klik na řádek otevře soubor na tom místě.
- **Mezi změnami přechází `f7` a `shift-f7`**, stejně tak `alt-f5` a `alt-shift-f5`. Platí to v diffu i v editoru.
- **Po změně souboru zůstane pohled na svém místě.** Kit umí jen vyměnit celý patch, přitom se vrátí nahoru a sbalí, co uživatel rozbalil. Řádek nahoře proto hledá `diff_view` podle toho, co je před změnou a za ní stejné. Jen na začátku diffu se zůstává na začátku, aby nová první změna byla vidět.
- **Diff souboru se po commitu nebo zahození zavře**, není co porovnávat. Zůstane ten, jehož soubor není uložený.
- **Diff nad 400 tisíc řádků se ukáže až na přání**, kit připravuje všechny řádky na vlákně okna.
- **Celý soubor kolem změn** má patch do 2 MB, nad to jen tři řádky. Soubor nad 20 MB se neporovnává. Co v diffu chybí, je v něm řečeno i s důvodem.

## Značky v editoru

Okraj editoru ukazuje řádky, které poslední commit nemá. Počítají se 200 ms po posledním stisku, do té doby je s řádky posouvá kit. Nový soubor značky nemá, byl by zelený celý.

## Čtení a zápis

- **Čte `git2`, zapisuje program `git`.** `git2` nepouští hooky, nepodepisuje a nezná filtry uživatele, commit by je mlčky přeskočil.
- **Zápisy čekají na prostředí z login shellu**, jinak by hook nenašel své programy. Commit nemá časový limit, hook může trvat minuty. Bez jména a e-mailu skončí chybou, git by si jinak jméno vymyslel.
- **Změny jednoho repozitáře jdou po jedné v pořadí, jak přišly**, druhou souběžnou by git odmítl. Fronta patří k vlastní složce gitu, takže commit v jednom worktree nedrží druhý.
- **Čtení na zápisy nečeká.** Kdo se zeptá na stav, když se zrovna čte, dostane až následující čtení a sdílí ho se všemi, kdo čekají: to rozběhnuté už mohlo změnu minout.
- **Patch se skládá v paměti ze dvou indexů**, do repozitáře se nic nezapisuje. Předpony cest jsou vždy `a/` a `b/`, i když má uživatel v gitu nastavené jiné.
- **Co není známé, je `None`**, ne nula ani prázdný text: počty řádků, větev složky bez repozitáře.

## Kdy se čte znovu

- **Stav se čte jen po hlášení sledování a jen u složky, kterou někdo používá.** Používaná je od prvního dotazu, dokud okno neřekne, že pracuje jen nad jinými (`Folders::watch`).
- **Každá změna souborů pošle událost o diffech**, i když je seznam změn stejný, protože text souboru může být jiný. Načte se jen diff, který je vidět, a stejný patch okno nepřekreslí.
- **Soubor repozitáře mimo složku se sleduje, až když se na něj někdo podívá.** Celý repozitář sledovat nejde, může jím být domovská složka a ta se mění pořád.

## Co neumí

Větve, push a pull, historii, blame, zahození jen části souboru a psaní přímo v diffu. Na to je [terminál](terminal.md).

## Crates

| Crate | Co v něm je |
| --- | --- |
| `git` | stav repozitáře, příprava, commit, zahození a diff |
| `git_view` | panel se změnami |
| `diff_view` | diff souboru nebo všech změn |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
