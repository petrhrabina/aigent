# Rozhodnutí

Co bylo při přestavbě Lapce na Aigent rozhodnuto bez uživatele, a proč. Co rozhodl uživatel, je v popisech PR a v `CLAUDE.md`.

## Licence a převzatý obsah

- **Ze Zedu se nekopíruje kód.** Jeho crates jsou GPL, Lapce je Apache 2.0. Výjimky mají volnou licenci: barvy tématu One (MIT, text v `defaults/one-dark-theme.LICENSE`) a protokol `agent-client-protocol` (Apache 2.0).
- **Diagramy Mermaid kreslí `merman`.** Některé jeho nepřímé závislosti jsou pod MPL 2.0. Ta platí po souborech a na náš kód se nerozšiřuje.
- **Lapce je v okně About mezi zdroji.** Jeho weby, Discord a Matrix tam nejsou, patří původnímu projektu.

## Crates

- **Názvy crates jsou bez předpony.** Konfigurace je `settings`, klávesy `keypress`. Crate `lapce` a typy `Lapce…` zůstávají, aby šly přebírat změny z původního projektu.
- **`workbench` se dál nedělí.** Dvacet dva jeho modulů tvoří kruh. Podle `task crates:analyze` se `workbench` překládá asi 8 s od nuly a po změně souboru trvá celý lokální překlad 5 až 9 s. Rozdělení by ušetřilo nejvýš pár sekund a znamenalo by přepsat vazby mezi oknem, panely a editory. Pravidlo `module-cycle` hlídá, že kruh neroste.
- **Co je `pub`, hlídá `cargo xtask lint` podle jmen.** Přesná analýza přes `rust-analyzer` trvá přes čtyři minuty, porovnání jmen tři sekundy. Něco přehlédne, ale nic si nevymyslí: všech 456 nálezů šlo zneveřejnit a projekt se přeložil.
- **`xtask` je samostatný workspace**, aby ho překlad aplikace a její testy nepřekládaly.

## Vzhled a chování

- **Panel Agent je vpravo nahoře**, stejně jako v Zedu. Jde přesunout jako ostatní panely.
- **Agent se při ukončení aplikace jen požádá o konec.** Aplikace na něj nečeká.
- **Aktualizace se hledají ve vydáních `petrhrabina/aigent`.** S adresou Lapce by se vydaný Aigent přepsal na Lapce.
- **Na vzdáleném stroji (SSH) běží proxy z vydání Lapce**, protože Aigent vlastní vydání nemá. Ta zprávy panelu Agent nezná, takže panel tam nemůže fungovat (vyzkoušené to není).
- **`.app` se podepisuje ad hoc**, tedy bez certifikátu. Pro vydání se zadá `CODESIGN_IDENTITY`.

## CI a postup

- **Větve se slučují jako jeden commit** (squash). Vynucuje to nastavení `main`.
- **Windows nemá CI ani kód.** Uživatel ho nepoužívá.
- **Cache překladu ukládá jen `main`**, a to při změně závislostí a každých šest hodin. Cache z větví by přetekly limit 10 GB a vytlačily tu společnou.
- **UI testy na Linuxu běží na čtyřech strojích, na macOS na jednom.** Strojů s macOS má GitHub málo a čeká se na ně, víc úloh by frontu prodloužilo.
- **`cargo shear` nesmí odebrat `strum`.** Potřebuje ho kód, který vytvoří `strum_macros`, a to nástroj nevidí.
- **Některé PR stály na nesloučených větvích**, aby se nečekalo na CI. Je to výjimka z pravidla, že větev začíná na `origin/main`.
- **PR #20 se sloučil bez CI.** GitHub počítá přeskočené kontroly draftu jako splněné. UI testy se pustily až na `main`. Draft má od té doby jednu kontrolu schválně červenou.
