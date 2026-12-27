# Aigent

- Editor kódu s terminálem v Rustu, fork [lapce/lapce](https://github.com/lapce/lapce) (Apache 2.0). UI staví na [Floem](https://github.com/lapce/floem).
- Kód je v `crates/`, binárka a UI testy v `crates/lapce`. Mapa crates a pravidla závislostí: [docs/crates.md](docs/crates.md).
- Výchozí nastavení, klávesy a témata jsou v `defaults/`.
- Příkazy vypíše `task`, aplikaci spustí `task run`.
- Kód a komentáře piš anglicky.
- UI test selže, když aplikace zaloguje ERROR, který test neočekává. Chyby nezamlčuj, loguj je.

## Pracovní postup

### Vždy

- Každá změna jde přes větev a PR do `main`, nikdy přímo do `main`.
- Před vytvořením každé větve aktualizuj lokální `main` (`git fetch` a `git pull --ff-only`). Větev pak vytvoř z `origin/main`.
- Lokálně pouštěj jen levné kontroly: formát, pravopis, clippy, jednotkové testy dotčených crates. UI testy běží v GitHub Actions.
- PR musí projít celým CI včetně UI testů na macOS. Pak se sloučí sám (auto-merge).
- Když CI selže, pusť lokálně jen testy, které v něm selhaly, i UI testy. Až projdou, pushni opravu do stejného PR. Opakuj, dokud CI neprojde.
- Po sloučení PR stáhni `main` a smaž větev lokálně i na GitHubu, případně i její worktree.

### Implementace z plan mode

- Plán uvádí název větve. Když je větví víc, uvádí název a rozsah každé z nich.
- Když to práci zrychlí a dává to smysl, rozděl ji mezi více agentů na pozadí.
- Každý agent pracuje ve vlastním worktree na vlastní větvi podle plánu.

### Implementace mimo plan mode

- Pracuje hlavní session sama na jedné větvi, bez worktree.
