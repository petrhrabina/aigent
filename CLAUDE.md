# Aigent

- Editor kódu s terminálem v Rustu, fork [lapce/lapce](https://github.com/lapce/lapce) (Apache 2.0).
- Okno se přepisuje z Floemu na gpui-kit podle [docs/plan.md](docs/plan.md). V repozitáři je teď jen backend, binárka a okno vzniknou ve fázi 1. Starý kód i jeho dokumentace jsou v tagu `floem-final`: `git show floem-final:crates/…`.
- Kód je v `crates/`. Mapa crates a pravidla závislostí: [docs/crates.md](docs/crates.md).
- `sidecar/` je crate `claude-agent` nad Claude Agent SDK, uvnitř s malým programem v TypeScriptu: [sidecar/README.md](sidecar/README.md). Bez `sidecar/dist` se workspace nepřeloží: úlohy Tasku si ho vyrobí samy, před samotným `cargo` pusť `task sidecar:build`. Placené `sidecar:e2e`, `sidecar:chat` a `sidecar:workflow` pouští jen uživatel.
- Výchozí nastavení a klávesy jsou v `defaults/`.
- Příkazy vypíše `task`. `Taskfile.yml` má jen sdílené proměnné, úlohy jsou podle tématu v `taskfiles/`.
- Uživatel vidí jméno Aigent. V kódu zůstává Lapce: typy `Lapce…`, proměnné `LAPCE_*` (nová je `AIGENT_HOME`, složka místo `~/.aigent`), složka `.lapce` v projektu a rozhraní pluginů.
- Aigent je aplikace jen pro macOS. Větev podle systému smí být jen tam, kde bez ní nejde překlad nebo test. Hlídá to `task checks:lint:structure`.
- Kód a komentáře piš anglicky.
- Chybu nejdřív potvrď testem, který kvůli ní padá, a teprve pak oprav kód. V commitu napiš, který test to je.
- Chyby nezamlčuj, loguj je.
- Každé tlačítko má tooltip, který řekne, co udělá. Pravidlo, které to hlídá, je do fáze 11 vypnuté.
- `pub` má v knihovně jen to, co čte jiný crate, jinak `pub(crate)`. Moduly netvoří kruhy. Hlídá to `task checks:lint:structure`, starší nálezy v `xtask/baseline.txt` a exporty, které četlo jen staré okno, v `xtask/unread.txt` se smí jen ubírat.
- Kontroly jsou podle okamžiku: `task checks:commit` pouští hook před commitem, `task checks:merge` hook před sloučením do `main`. `task checks:build` před vydáním pouští uživatel, agent jen na jeho výslovný pokyn. Druhy testů a kam který patří: [docs/testing.md](docs/testing.md).
- Než rozdělíš crate, podívej se na `task crates:analyze` (co ušetří překlad) a `task crates:exports` (co patří jinam).

## Pracovní postup

### Vždy

- Vše probíhá lokálně: kvalitu hlídají git hooky a větve se slučují tady. GitHub se nepoužívá.
- Po naklonování spusť `task repo:setup`. Zapne git hooky z `.githooks` a pravidla slučování.
- Malou změnu commitni rovnou do `main`, větší nebo souběžná práce patří do větve.
- Větev stačí vytvořit. Hook `post-checkout` ji posadí na nejnovější `main` a smaže sloučené větve a jejich worktree.
- Před commitem pustí hook `task checks:commit`: formát, clippy s opravami, pravopis, strukturu crates, závislosti, překlad a testy. Opravy přidá do commitu sám.
- Hotovou větev sluč v hlavní složce: `git merge <větev>`, na pozadí a s dostatečným limitem času. Hook nad sloučeným kódem pustí `task checks:merge`. Nepoužívej `--ff`, hook by se přeskočil. Naráz smí běžet jen jedno sloučení.
- Když kontrola při sloučení selže, sloučení zůstane rozdělané. Vrať ho `git merge --abort`, oprav příčinu ve větvi a sluč znovu.
- Hooky nikdy nepřeskakuj přes `--no-verify`.
- Nový worktree dostane od hooku klon `target/ci` (kontroly a testy) a `target/fastdev` (spuštění aplikace) z hlavní složky, takže překládá jen náš kód. Úlohy Tasku překládají přes `sccache`, když je nainstalovaný (`brew install sccache`).
- První commit v novém worktree i tak trvá pár minut, pusť ho na pozadí.
- Push jen na pokyn uživatele.

### Implementace z plan mode

- Plán uvádí název větve. Když je větví víc, uvádí název a rozsah každé z nich.
- Když to práci zrychlí a dává to smysl, rozděl ji mezi více agentů na pozadí.
- Každý agent pracuje ve vlastním worktree na vlastní větvi podle plánu. Worktree zakládá jen nástroj `EnterWorktree` nebo `Agent` s `isolation: "worktree"`, `git worktree add` je zakázaný. Vznikne v `.claude/worktrees/<název>` na větvi `worktree-<název>`, kterou agent hned na začátku přejmenuje podle plánu a posadí na hlavní větev: `git branch -m <větev> && git reset --hard main`.
- Vedle hlavní složky smí být nejvýš 2 worktree, hlídá to `.claude/hooks/limit-worktrees.ts`. Dalším agentům dej práci, až se místo uvolní.

### Implementace mimo plan mode

- Pracuje hlavní session sama v hlavní složce, bez worktree.
- Když na změně pracuje uživatel s agentem spolu, zkouší si ji uživatel přes `task run`. Větev se slučuje až ve chvíli, kdy řekne, že je to podle jeho představ.
