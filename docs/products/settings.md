# Nastavení, klávesy a motivy

Všechno, co jde v Aigentu nastavit, leží ve složce `~/.aigent` (jinou dá `AIGENT_HOME`):

| Co | Kde | Výchozí hodnoty |
|---|---|---|
| nastavení | `settings.toml` | [defaults/settings.toml](../../defaults/settings.toml) |
| klávesy | `keymap.toml` | [defaults/keymap.toml](../../defaults/keymap.toml) |
| motivy | `themes/*.json` | motivy kitu a One Dark |

Soubory nemusí existovat. Změna platí hned, bez restartu. Když je v souboru chyba, okno řekne řádek a důvod,
chybná hodnota drží svou poslední dobrou a ostatní platí. Do souboru, který není TOML, aplikace nic nezapíše.

## Nastavení

Okno nastavení otevře `cmd-,`, soubor příkaz `Open Settings File`. Okno zapisuje jen to, co se liší od
výchozí hodnoty, a nechá v souboru komentáře i klíče, které nezná. V souboru tedy stačí jen rozdíly:

```toml
[window]
theme       = "system"        # dark, light, nebo podle systému
light_theme = "Default Light"
font_size   = 15

[editor]
font_family    = "JetBrains Mono"
line_height    = 1.6
format_on_save = true
autosave_delay = 1000         # ms po posledním písmenu, 0 je nikdy

[terminal]
background      = "#1D1F21"
scrollback      = 50000
shell           = "/opt/homebrew/bin/fish"
shell_arguments = ["-l"]

[files]
left_out = [".git", ".DS_Store", "*.min.js", "/dist"]

[claude]
program = "/opt/homebrew/bin/claude"

[plugins]
folder = "/Users/jana/code/aigent-plugins"
```

- Klíče mají `_`. Starší zápis s `-` (`font-size`) se čte dál. Když je v souboru klíč v obou podobách, platí ta s `_` a okno
  řekne řádek té druhé. Změna z okna přepíše starý klíč na nový na stejném místě.
- Všechna nastavení s popisem jsou v okně a v [schématu](../../assets/schemas/settings.json).
- `font_family = ""` a `font_size = 0` v terminálu znamená písmo editoru. Když zvolené písmo terminálu není
  nainstalované, má Menlo. Vlastnosti motivu, které mění písmo,
  neplatí, písmo je vždy z nastavení.
- `tab_width` je šířka znaku tabulátoru. Odsazení mezerami se pozná ze souboru.
- `left_out` má vzory jako `.gitignore`. Co jim odpovídá, není ve stromu, v seznamu souborů ani v hledání. Seznam
  nahrazuje výchozí, nepřidává se k němu.
- Automatické uložení soubor neformátuje a neuloží ho, když ho mezitím změnil jiný program.
- Barvy terminálu (`background`, `palette`, …) se píšou jako `"#292C33"` a nezávisí na motivu okna. `palette` jich
  má vždy 16: černá, červená, zelená, žlutá, modrá, purpurová, azurová a bílá, pak jejich světlé podoby. Soubory
  s nastavením aplikace Ghostty Aigent nečte.
- Změna nastavení terminálu platí hned i v otevřených terminálech. `click_moves_cursor` a skok na příkaz
  (`cmd-up`, `cmd-down`) potřebují zsh a nainstalovanou aplikaci Ghostty, z které se bere integrace.
- `notify_after_seconds` je, po kolika sekundách běhu pošle konec příkazu nebo úlohy oznámení macOS, když uživatel není
  v tom terminálu. 0 je vypne. Příkaz potřebuje zsh a aplikaci Ghostty jako výše, oznámení posílá jen nainstalovaný Aigent.
- `shell` platí pro nový terminál. `program` pro další spuštění Clauda, a když už běží, až po novém startu Aigentu.

### Profily Clauda

Profil je složka Claude Code (účet, jeho nastavení a rozhovory) a presety, které se v něm nabízejí. Když je profilů víc,
nabídne je pluskové tlačítko u threads. Klávesa a paleta založí thread v prvním z nich a pod prvním běží i workflows.

```toml
[[claude.profiles]]
name           = "Ultra"            # povinné, každý má jiné
config_dir     = "~/.claude"        # povinné, celá cesta, nebo od ~/
default_preset = "Auto"             # bez něj platí ten z [claude]
presets        = ["Auto", "Plan"]   # bez něj všechny

[[claude.profiles]]
name       = "Work"
config_dir = "~/.claude-work"
```

- Bez `[[claude.profiles]]` je jeden profil: složka z `CLAUDE_CONFIG_DIR`, jinak `~/.claude`.
- Threads všech profilů jsou v jedné řadě. Když je profilů víc, řekne nápověda nad záložkou, ze kterého thread je.
- Thread si pamatuje profil i jeho složku. Po přejmenování profilu patří dál ke stejné složce. Když profil ze souboru zmizí,
  jeho threads, se kterými se v Aigentu pracovalo, zůstanou a místo profilu ukazují složku.
- Dva profily mohou mít stejnou složku, třeba s jinými presety. Rozhovor, který vidí víc složek (odkaz na společné
  `projects`), je v řadě jednou.
- Chybný profil okno ohlásí i s řádkem a vynechá, ostatní platí. Když jsou chybné všechny, platí obvyklá složka.
- Změna platí hned. Rozhovory, které právě běží, pokračují.

### Presety Clauda

Preset je pojmenovaná volba modelu, úsilí a režimu. Každý má pod zprávou pro Clauda tlačítko a ta tlačítka nahradí
tři nabídky. Vedle nich je napsané, co platí teď.

Výchozí jsou dva: `Auto` (Opus, úsilí `medium`, režim `auto`), se kterým začínají nové threads, a `Plan` (Fable, úsilí
`xhigh`, režim `plan`). Když napíšeš vlastní, nahradí oba. S `claude.presets = []` nebudou žádné a zůstanou nabídky.

```toml
[claude]
default_preset = "Daily"      # s ním začínají nové threads, i ten worktree

[[claude.presets]]
name   = "Daily"              # jediné povinné, každý má jiné
model  = "opus"               # nebo celé jméno i s verzí
effort = "medium"
mode   = "plan"               # default, acceptEdits, plan, auto, dontAsk
system = "Be brief."          # přidá se k systémovému promptu

[[claude.presets]]
name = "Plan"
mode = "plan"
```

- Kliknutí nastaví jen to, co preset jmenuje. Co Claude nenabízí, řekne poznámka v threadu, zbytek platí. Dokud Claude
  neběží, volba zůstane a poznámka přijde po jeho startu.
- Vybraný je preset, kterému odpovídá, co v threadu platí teď. Když jich je víc, ten, který jmenuje nejvíc.
- `system` platí jen pro thread, ve kterém ještě nic nebylo řečeno. Rozhovoru, který už běží, ho Claude Code změnit neumí.
  Thread si svůj text drží i po restartu, také když se preset v souboru změní nebo zmizí. Text není v logu ani v deníku.
- Režim `bypassPermissions` preset mít nesmí, Claude by se na nic neptal.
- Chybný preset okno ohlásí i s řádkem a vynechá, ostatní platí.
- Když vlastní presety nemají `Auto` a `default_preset` nenapíšeš, začínají nové threads bez presetu. Totéž udělá
  `default_preset = ""`.
- Vlastní presety se čtou jen z `~/.aigent/settings.toml`. Soubor ve složce projektu se nečte, cizí repozitář tedy žádný
  nepřidá.
- Změna souboru změní hned tlačítka, ne threads, které už jsou.

### Pluginy

`plugins.folder` je složka repozitáře s pluginy a jejich seznamem `index.toml`. Když otevřeš soubor v jazyce, pro který
žádný plugin nemáš, Aigent ho odtud nainstaluje a spustí. Prázdná hodnota nic sama neinstaluje. Platí od dalšího
otevřeného souboru, stejně jako změna seznamu.

Co je nainstalované a co se nainstalovat dá, ukazuje okno nastavení na stránce Plugins. Tam se plugin instaluje,
aktualizuje, vypíná, spouští znovu a odebírá.

- Plugin, který jsi vypnul nebo odebral, se sám nevrátí. Vypnuté a odebrané jsou v `plugins/.choice.json`.
- Plugin, který v seznamu nahrazuje jiný (`replaces`), ten starý odebere. Když to nejde, vypne ho.
- Sám se plugin neaktualizuje. Tlačítko Update má ten, který má v seznamu jinou verzi nebo při stejné verzi jiný otisk.
  Otisk nainstalovaného je v jeho složce v `.sha256`, plugin přidaný jinak ho nemá a počítá se jako jiný.
- Balíček s jiným otiskem, než je v seznamu, se nerozbalí a okno to řekne. Nejčastěji chybí Git LFS (`task setup` v repozitáři).
- Plugin zkopírovaný do `~/.aigent/plugins` ručně se najde při dalším spuštění.
- `plugins/.compiled` jsou přeložené programy pluginů. Jde smazat, vyrobí se znovu.

## Klávesy

Jeden řádek souboru je klávesa, jméno akce a případně místo, kde platí. Soubor otevře `cmd-k cmd-s`. Jména akcí
i klávesy, které teď platí, ukazuje okno nastavení na stránce Keys.

```toml
# Nová klávesa. Akorda jsou oddělená mezerou.
[[keys]]
key    = "cmd-k cmd-b"
action = "aigent::ToggleSidebar"

# S pomlčkou před jménem klávesa akci už nedělá.
[[keys]]
key    = "cmd-b"
action = "-aigent::ToggleSidebar"

# Jen v editoru souboru.
[[keys]]
key     = "cmd-shift-d"
action  = "input::CopyLineDown"
context = "Input && mode == editor"

# V terminálu patří klávesa programu, který v něm běží.
[[keys]]
key     = "ctrl-left"
action  = "none"
context = "Terminal"
```

- **Klávesa:** `cmd`, `ctrl`, `alt`, `shift` a písmeno nebo jméno (`enter`, `escape`, `tab`, `space`, `up`,
  `pagedown`, `f7`, …), spojené pomlčkou.
- **Místo (`context`):** `Terminal`, `ThreadRequest` (Claude se na něco ptá), `ThreadMessage` (pole se zprávou
  pro Clauda: `thread::SendNow` je `cmd-shift-enter`, `thread::SendToQueue` `cmd-alt-enter`), `Input && mode == editor` (editor
  souboru), `Input` (každé textové pole). Bez něj platí v celém okně, i tam, kde má klávesa jinou výchozí práci.
- Klávesa bez `context` vyhraje i nad výchozí klávesou, která místo má. Odebrání (`-akce`) platí také jen v zadaném místě, nebo všude.
- Pozdější řádek vyhrává. Dva řádky se stejnou klávesou i místem ohlásí okno jako chybu a platí druhý.
- Paleta, tlačítko palety v titulku i nabídka macOS ukazují klávesu, která právě platí.

## Motivy

Příkaz `Change Theme` (v paletě předpona `*`) ukazuje motiv na okně už při pohybu v seznamu, enter ho vybere
a escape vrátí ten původní. Vlastní motiv je soubor JSON ve formátu gpui-component ve složce `~/.aigent/themes`,
otevře ji příkaz `Show Themes Folder in Finder`:

```json
{
  "name": "Moje motivy",
  "themes": [
    {
      "name": "Noc",
      "mode": "dark",
      "colors": {
        "background": "#101418",
        "foreground": "#d8dee9",
        "primary.background": "#88c0d0"
      }
    }
  ]
}
```

- Barva, která v souboru chybí, je z výchozího motivu kitu. Úplný příklad je
  [One Dark](../../crates/ui/themes/one-dark.json).
- Tmavý a světlý motiv se volí zvlášť, `theme` říká, který z nich platí.
- Motiv s neznámým jménem okno ohlásí a použije výchozí.

## Jak to funguje uvnitř

- **Nastavení je tabulka `SETTINGS` v crate `settings`:** klíč, název, popis, druh a meze. Kreslí se z ní okno, kontroluje soubor a hlídá schéma, takže se nerozejdou.
- **Změna v okně platí hned a do souboru jde za 400 ms**, číslo se píše po číslicích. Co ještě čeká, se dopíše při konci aplikace.
- **Soubor mění `toml_edit`**, který umí změnit jednu hodnotu a nechat komentáře.
- **Výchozí klávesy jsou jen v `defaults/keymap.toml`** a váže je jedno místo, `workbench/src/keymap.rs`: klávesy kitu, výchozí, uživatelovy. Po změně se naváží všechny znovu. Klávesa navázaná jinde v kódu by se po odebrání vrátila.
- **Jméno klávesy se kontroluje proti seznamu.** GPUI vezme za klávesu každé slovo a překlep by jen nic nedělal.

## Co neumí

Upravovat klávesy, barvy motivu a presety v okně, jde to jen v souborech. Nastavení pro jeden projekt nebo workspace není.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `settings` | tabulka nastavení, čtení a zápis souborů |
| `settings_view` | stránka nastavení |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
