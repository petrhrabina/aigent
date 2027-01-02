# Pravidla kódu

Co musí splňovat kód v Rustu a odkud se nesmí nic převzít. Stavba částí a závislostí je v [overview.md](overview.md), pravidla crates v [crates.md](crates.md#the-rules).

## Clippy

Pravidla jsou v `[workspace.lints]` v kořenovém `Cargo.toml` a v `clippy.toml`. Jsou to chyby, ne varování.

- **Platí celá skupina `clippy::pedantic`** a k ní zákaz `unwrap`, zahozeného `Result`, zbytečné kopie, `dbg!` a `todo!`. `unwrap` smí zůstat v testech.
- **Kde selhání vylučuje stav programu**, je `expect` s větou, proč.
- **Výjimka je `#[expect(…, reason = "…")]` na místě**, ne `#[allow]` a ne v kořenovém `Cargo.toml`. Když přestane být potřeba, překladač to ohlásí. Obvyklé výjimky: převod čísla, u kterého důvod říká jeho mez, a funkce, která je jen tabulka.
- **Chyba se nezahazuje bez záznamu.** `.ok()` a `unwrap_or_default()` nad `Result` jen s logem.
- **Soubory, programy a proměnné prostředí** mají každé svůj crate, přímé volání `std` odmítne `clippy.toml` i v testech. Skripty sestavení (`build.rs`) mají výjimku, nejsou součást aplikace.

## `unsafe`

`unsafe` je chyba v celém workspace. Výjimka je `#[expect(unsafe_code, reason = "…")]` a důvod jmenuje, co bezpečné volání neumí. Každý blok má komentář `// SAFETY:`.

V kódu aplikace jsou dvě: načtení stažené gramatiky (knihovna v C) a otázka před koncem aplikace, na kterou GPUI nemá místo. V testech jde o proměnné prostředí, cestu k nastavení v `git2` a volání přes `objc2`.

## Zápis

- **Kód a komentáře jsou anglicky.**
- **Každá veřejná funkce s `Result` má oddíl `# Errors`**, kdy selže. Druh chyby jmenuje odkazem, ostatní větou. Metody traitů ho mají u traitu, ne u implementace.
- **`use …::*` se nepoužívá**, kromě `super::*` v testech a `prelude::*`. Soubor tak říká, co z kitu bere, a nové jméno v kitu ho nemůže změnit.
- **Rust má jeden formát** pro celý repozitář, TypeScript svůj (`sidecar/claude/bunfig.toml`).

## Verze

- **Rust je pevný v `rust-toolchain.toml`.** Nová verze přináší nová varování a ta by shodila kontroly bez změny kódu. Zvyšuje se ručně.
- **GPUI je v programu jen jednou a jen přes `gpui_kit`.** Cizí crate nad GPUI by přinesl jinou verzi s jinými typy.
- **`tracing` je jen jeden.** Druhá verze by měla vlastního odběratele a její logy by se ztratily.
- **Tree-sitter je ve stejné verzi jako v kitu**, jeho knihovna v C smí být v programu jen jednou.

Jedinou verzi GPUI a `tracing` hlídá úloha `licenses`.

## Licence

Aigent je pod Apache 2.0. Povolené licence závislostí vyjmenovává `.config/deny.toml`. Co je převzaté z Lapce, říká [README](../../README.md#license-and-attribution).

- **Ze Zedu se nekopíruje kód**, je pod GPL. Je vzorem technických řešení: čte se, jak potíž řeší a proč, a zapíše se to vlastními slovy. Ani ikony Zedu se nepřebírají.
- **Skripty aplikace Ghostty** jsou pod GPL. Čtou se z nainstalované aplikace, v repozitáři nejsou.
- **`gpui-keybinding` a `boltz-terminal` se použít nesmí.** První je pod GPL, druhý uvádí Apache 2.0, ale většina jeho kódu se shoduje s kódem Zedu.
- **MPL 2.0 u závislostí nevadí**, platí po souborech a na náš kód se nerozšiřuje. Přináší ji `merman`, který kreslí diagramy.
