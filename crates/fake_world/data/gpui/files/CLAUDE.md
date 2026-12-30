# ADE – PoC v GPUI

PoC okna pro správu workspaces, projektů, sessions a workflows. Ladí se tu vzhled a chování
pro aigent (`~/code/ade/aigent`). Data jsou mock, žádný agent se nespouští.

## Model

| Pojem | Co to je | Co má |
|---|---|---|
| Workspace | codebase, má `cwd` hlavní složky | pages (dokumentaci), workflows, projekty, vlastní sessions |
| Project | dlouhodobý kontext práce, nezaniká | pages, worktrees, sessions, běhy workflows |
| Worktree | místo práce s vlastním `cwd` a větví, vzniká a zaniká | jednu hlavní session (pod každým profilem) |

- Session se řadí podle `cwd`. Odkaz na projekt se použije, jen když `cwd` není žádný worktree.
- Session jde založit jen ve workspace. Hlavní session worktree vznikne, když ho uživatel poprvé otevře.
- Projekt nemusí mít worktree, pracuje pak v hlavní složce.
- Agent na projektu dostane dokumentaci workspace a projektu.
- Workflow patří workspace, běh patří projektu.

## Crates

| Crate | Co dělá |
|---|---|
| `domain` | typy modelu, pravidla a trait `Backend`, bez GPUI |
| `mock_backend`, `workflows` | mock svět podle skutečných projektů a simulace běhů |
| `disk_backend` | skutečné workspaces, sessions a soubory, na disk nic nezapisuje |
| `app_state` | stav aplikace, všechny akce a volání backendu |
| `diagnostics` | log běhu a deník problémů |
| `ui` | společné části stránek |
| `sidebar`, `overview`, `project_view`, `session_view`, `workflow_view`, `file_view`, `problems_view` | části okna |
| `workbench`, `app` | složení okna, spuštění |

Views stav jen čtou a volají metody `AppState`. Nová data znamenají metodu v `Backend`, `Slot`
a pole v `Data`. Nová akce znamená metodu v `app_state/src/actions.rs`, která začne `note`.

Pojmy v kódu: `View` je to, co ukazuje pravá část okna, `Page` stránka dokumentace.
Průzkumník souborů je `FileExplorer`, v UI jen „Explorer“, aby se odlišil od dalších průzkumníků.
Přehled (`View::Overview`, `View::Project`) je hlavní stránka v Pages.

## Odevzdání práce

Práci odevzdávej vždy přes `task build`. Hotová je, až když celý projde, a po poslední úpravě
kódu ho pusť znovu. Uživatel pak spouští jen `task run`, který nic nekontroluje ani nepřekládá.
Když `task build` neprojde, oprav příčinu, kontroly ani testy nevypínej.

## Příkazy

| Příkaz | Co udělá |
|---|---|
| `task build` | opravy a kontroly (clippy), formátování, všechny testy a sestavení |
| `task run` | jen spustí to, co sestavil poslední `task build` |
| `task app` | přeloží a spustí nad mockem, bez kontrol |
| `task app:disk` | spuštění nad skutečnými daty |
| `task app:preview` | obrázky stránek do `var/preview` |
| `task errors` | problémy posledního běhu, `task errors -- 3` celý třetí od konce |

`ADE_MOCK_DELAY_MS` mění zdržení mocku (výchozí 100), `ADE_LOG_DIR` složku s logy.

## Rozhovor

`session_view` je chat se session podle agent panelu ve forku Zedu (`~/code/ade/zed-fork/docs/fork`).
Detail agenta z workflow (`workflow_view/src/agent_detail.rs`) je něco jiného a chat nepoužívá.
Odpovědi simuluje `mock_backend/src/chat.rs`, kroky jsou v `conversation.rs`. Zpráva se slovem
`fail` skončí chybou, režim Manual se ptá na povolení. Sessions z disku mají `chat: None` a jdou jen číst.

## Chyby

Nic se nezamlčuje. Žádné `.ok()`, `let _ =` ani `.flatten()` nad `Result` bez záznamu. Seznam,
který se nepodařilo načíst celý, vrátí `Listing` s `problems`.

- `var/log/run-*.jsonl`: vše z jednoho běhu. Když chybí poslední řádek „the run ended“, aplikace spadla.
- `var/log/problems.jsonl`: každý WARN, ERROR a panika. Pole `actions` říká, co uživatel dělal,
  `log` co předcházelo, `state` co bylo vybrané, `error` řetěz příčin.

Varování o písmech a o jazycích bez obarvení (`EXPECTED_WARNINGS` v `diagnostics`) jsou jen v souboru běhu.

Oprava chyby: najít záznam, napsat test, který selže stejně (`app_state/tests`, `workbench/tests`),
a opravit kód. Mock začíná vždy stejně, takže akce z `actions` jdou zopakovat.

Mock má schválně rozbité položky: `phpilot` napoprvé nenačte sessions, `builders` má poškozenou session,
stránka `Release/Rollback` v `aigent` nejde přečíst, `Release` selže v kroku Publish, „Session with
a locked archive“ nejde archivovat, `mermaid-first-try` nemá složku, `locked.txt` nejde číst.

Skutečné seznamy souborů a texty pro mock jsou v `mock_backend/data`, za běhu se z disku nečtou.

## Psaní kódu

Komentáře česky, kód a texty v UI anglicky. Kód Zedu nekopírovat, je pod GPL.
Dokumentace `gpui-kit` není přesná, platí zdrojáky v `~/.cargo/registry/src/*/gpui-component-1.2.0`.
