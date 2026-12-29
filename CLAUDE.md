# Aigent

- Editor kódu s terminálem v Rustu, fork [lapce/lapce](https://github.com/lapce/lapce) (Apache 2.0). UI staví na [Floem](https://github.com/lapce/floem).
- Kód je v `crates/`, binárka a UI testy v `crates/lapce`. Mapa crates a pravidla závislostí: [docs/crates.md](docs/crates.md).
- Výchozí nastavení, klávesy a témata jsou v `defaults/`.
- Příkazy vypíše `task`, aplikaci spustí `task run`. `Taskfile.yml` má jen úlohy aplikace a sdílené proměnné, ostatní úlohy jsou podle tématu v `taskfiles/`.
- Uživatel vidí jméno Aigent. V kódu zůstává Lapce: crate `lapce`, typy `Lapce…`, proměnné `LAPCE_*`, klíče barev `lapce.*`, složka `.lapce` v projektu a rozhraní pluginů.
- Aigent je aplikace jen pro macOS. Na Linuxu se překládá kvůli levnějším testům v CI a chová se tam stejně jako na macOS (klávesy, popisky, okna). Větev podle systému smí být jen tam, kde bez ní nejde překlad nebo test. Hlídá to `task checks:lint:structure`.
- Kód a komentáře piš anglicky.
- Chyby za běhu jsou v deníku JSONL se stavem oken a posledními akcemi, vypíše je `task errors`. Popis: [docs/errors.md](docs/errors.md).
- Chybu nejdřív potvrď testem, který kvůli ní padá, a teprve pak oprav kód. V PR napiš, který test to je.
- UI test selže, když aplikace zaloguje ERROR, který test neočekává. Chyby nezamlčuj, loguj je.
- Každé tlačítko má tooltip, který řekne, co udělá: `.does(…)`. Hlídá to `task checks:lint:structure`.
- `pub` má v knihovně jen to, co čte jiný crate, jinak `pub(crate)`. Moduly netvoří kruhy. Hlídá to `task checks:lint:structure`, starší nálezy v `xtask/baseline.txt` se smí jen ubírat.
- Kontroly mají úrovně: `task checks` při práci, `task checks:build` než řekneš, že je hotovo. `task checks:release`, `task test:system` (otevírá okna) a `task test:e2e` (čerpá kvótu Clauda) pouští uživatel, agent jen na jeho výslovný pokyn. Druhy testů a kam který patří: [docs/testing.md](docs/testing.md).
- Když `task test:visual` ukáže jiný obrázek, prohlédni si ho. Uložený přepiš jen tehdy, když je změna vzhledu záměr, a řekni to uživateli.
- Než rozdělíš crate, podívej se na `task crates:analyze` (co ušetří překlad) a `task crates:exports` (co patří jinam).

## Pracovní postup

### Vždy

- Každá změna jde přes větev a PR do `main`, nikdy přímo do `main`.
- Po naklonování spusť `task repo:setup`. Zapne git hooky z `.githooks`, které hlídají pravidla níže.
- Větev stačí vytvořit. Hook `post-checkout` stáhne `origin`, posune lokální `main`, posadí novou větev na `origin/main` a smaže větve a worktree sloučených PR.
- Před commitem pustí hook `pre-commit` formát, clippy s opravami, pravopis, strukturu crates, závislosti, `cargo check`, testy bez UI testů a testy, které na větvi selhaly v CI. Opravy přidá do commitu sám. Necommituj s `--no-verify`.
- Nový worktree dostane od hooku klon `target/ci` (kontroly a testy) a `target/fastdev` (`task run`) z hlavní složky, takže překládá jen náš kód. Úlohy Tasku překládají přes `sccache`, když je nainstalovaný (`brew install sccache`).
- První commit v novém worktree i tak trvá pár minut, pusť ho na pozadí.
- UI testy běží v GitHub Actions, na Linuxu rozdělené na čtyři stroje (`LAPCE_TEST_SHARD=2/4`). Lokálně se pouští jen ty, které v CI selhaly: `task test:ci-failed`.
- Draft PR má v CI schválně jednu červenou kontrolu, testy se pustí až po označení „ready“.
- PR musí projít celým CI včetně UI testů na macOS. Pak se sloučí sám (auto-merge).
- Když CI selže, oprav příčinu a commitni. Hook selhané testy pustí znovu. Pak pushni do stejného PR a opakuj, dokud CI neprojde.
- Po sloučení PR stáhni `main`. Větev na GitHubu smaže GitHub, lokální větev a worktree smaže `task repo:prune` nebo hook při vytvoření další větve.

### Implementace z plan mode

- Plán uvádí název větve. Když je větví víc, uvádí název a rozsah každé z nich.
- Když to práci zrychlí a dává to smysl, rozděl ji mezi více agentů na pozadí.
- Každý agent pracuje ve vlastním worktree na vlastní větvi podle plánu. Worktree zakládá jen nástroj `EnterWorktree` nebo `Agent` s `isolation: "worktree"`, `git worktree add` je zakázaný. Vznikne v `.claude/worktrees/<název>` na větvi `worktree-<název>`, kterou agent hned na začátku přejmenuje podle plánu a posadí na hlavní větev: `git branch -m <větev> && git fetch origin && git reset --hard origin/main`.
- Vedle hlavní složky smí být nejvýš 2 worktree, hlídá to `.claude/hooks/limit-worktrees.ts`. Dalším agentům dej práci, až se místo uvolní.

### Implementace mimo plan mode

- Pracuje hlavní session sama na jedné větvi, bez worktree.
- Když na změně pracuje uživatel s agentem spolu, zůstává větev lokální: testy běží lokálně a uživatel si ji zkouší přes `task run`. Push a PR až ve chvíli, kdy řekne, že je to podle jeho představ.
