## Kontrolní seznam: SKILL.md

Platí [dokumentace skillů](https://code.claude.com/docs/en/skills), otevři ji a nic nehádej. Zápis hlavičky, proměnných
a příkazů už prošel skriptem. Tady ověř, že dělají to, co mají.

### Smysl a obsah

- [ ] Úvod říká, proč skill existuje a jaký problém řeší. Stačí 1 odstavec.
- [ ] `description` říká, co skill udělá a kdy ho použít, slovy, kterými si o to uživatel řekne.
- [ ] Postup jsou kroky v pořadí, v jakém se dělají, a u každého jde poznat, že je hotový.
- [ ] Je jasné, co má agent na konci vrátit.
- [ ] Je tu jen to, co agent potřebuje při každém spuštění.
  - Podklad pro některé případy je v souboru vedle a odkaz na něj říká, kdy ho otevřít.
- [ ] Neopakuje, co vypíše spouštěný skript nebo co ohlídá nástroj: limity, seznamy pravidel, návody k opravám.
- [ ] Není tu, jak upravovat samotný skill. To patří do `.claude/rules/` s `paths` na jeho soubory.
- [ ] Popis skriptů, přepínačů a výstupů odpovídá jejich kódu. Skript si k tomu otevři.

### Spuštění

- [ ] Skill s následky, které nejdou vrátit, má `disable-model-invocation: true`, aby ho spustil jen uživatel.
- [ ] `allowed-tools` povoluje jen příkazy, které skill opravdu potřebuje, a `*` je až za pevnou částí příkazu.
- [ ] S `context: fork` text stačí sám o sobě: agent nevidí rozhovor a na nic se nezeptá.
- [ ] `model` a `effort` odpovídají náročnosti práce. Bez důvodu v hlavičce nejsou.

### Příkazy při načtení

Blok ```` ```! ```` a řádkový tvar !`příkaz` spustí Claude Code ještě předtím, než agent text uvidí.

- [ ] Příkaz skončí kódem 0 i tehdy, když něco najde, jinak se skill vůbec nenačte. Ověř to v kódu skriptu.
- [ ] Doběhne do 2 minut, na nic se neptá a neudělá nic, co uživatel spuštěním skillu nechtěl.
- [ ] Výstup má do 30 000 znaků. Z delšího dostane agent jen cestu k souboru a krátkou ukázku.
- [ ] Výstup je u kroku, který ho potřebuje, nebo na konci, a text předtím říká, co s ním dělat.

### Proměnné

- [ ] `${CLAUDE_SKILL_DIR}` začíná cestu k souborům skillu, `${CLAUDE_PROJECT_DIR}` cestu k souborům projektu.
- [ ] Skill s argumenty má `argument-hint` a říká, co dělat, když argument chybí.
  - Nevyplněný `$ARGUMENTS[0]` zůstane v textu tak, jak je. Pojmenovaný argument zmizí.
- [ ] Argument v příkazu při načtení je v uvozovkách a nemůže změnit, co se spustí.
