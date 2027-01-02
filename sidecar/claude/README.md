# claude_agent

Rust crate, přes kterou aplikace používá Claude Code. Anthropic vydává Claude Agent SDK jen pro TypeScript a Python, proto je uvnitř crate malý přeložený program (sidecar), který SDK volá. Aplikace o něm neví a nepotřebuje Bun ani Node.js.

```mermaid
flowchart LR
  app["Aplikace"] --> crate["crate claude_agent"]
  crate <-->|"JSON-RPC po řádcích"| sidecar["sidecar uvnitř crate"]
  sidecar --> sdk["Claude Agent SDK"]
  sdk -->|"proces na rozhovor"| claude["Claude Code"]
```

Program je ve stejném repozitáři jako crate, takže mezi jeho úpravou a spuštěním není vydání ani stahování. Je ve složce `sidecar/claude/` (balíček `@aigent/claude_agent`), crate v `crates/claude_agent`. Úlohy obou se pouští z kořene repozitáře, `task --list` je vypíše jako `sidecar:claude:*`.

Stejné API stačí na panel agenta (dlouhý rozhovor s povoleními) i na workflow (jeden dotaz s typovaným výstupem). Běží jen na macOS s Apple Silicon.

## Co patří do TypeScriptu a co do Rustu

TypeScript je dočasný. Až vyjde Claude Agent SDK pro Rust, zahodí se `src/` a z crate `sidecar.rs`, `outgoing.rs`, `program.rs` a `build.rs`. Veřejné API zůstane, takže se aplikace nezmění. Proto v něm nic nesmí připomínat sidecar ani jména funkcí z TypeScriptu.

- **TypeScript:** spuštění a řízení rozhovoru přes SDK, předání zpráv a voleb beze změny, dotaz na povolení, nástroje aplikace jako MCP server.
- **Crate:** typy, spuštění programů, stav rozhovorů, provedení nástrojů, kroky workflow.
- **Aplikace:** vzhled, historie, rozhodování o povolení, skladba workflow, účty.

Nová funkce začíná otázkou, jestli ji spolehlivě zvládne Rust. Když ano, do TypeScriptu nepatří.

## Co je kde

```text
crates/claude_agent/   # crate, kterou používá aplikace
├── src/
│   ├── claude.rs         # Claude: start a otevření rozhovoru
│   ├── session.rs        # Session a úprava zprávy
│   ├── event.rs          # události rozhovoru
│   ├── outgoing.rs       # co jde procesu s SDK a odpovědi na jeho otázky
│   ├── questions.rs      # povolení a formuláře MCP serverů
│   ├── info.rs           # modely, limity, kontext a výstup úloh
│   ├── conversations.rs  # uložené rozhovory
│   ├── task.rs           # krok workflow s typovaným výstupem
│   ├── schema.rs         # schéma výstupu známé až za běhu
│   ├── tool.rs           # funkce aplikace jako nástroj Clauda
│   ├── options.rs        # volby rozhovoru
│   ├── message.rs        # typy zpráv
│   ├── sidecar.rs        # proces, kontrola verze a JSON-RPC
│   └── program.rs        # rozbalení sidecaru, hledání Claude Code
├── build.rs              # vloží program a odmítne zastaralý
├── examples/             # chat a workflow
├── benches/              # měření rychlosti
└── tests/
    ├── claude.rs            # celá cesta, Clauda hraje StandInClaude
    ├── real.rs              # skutečný Claude Code, jen model hraje FakeApi
    ├── samples.rs           # typy proti anonymním skutečným zprávám v samples/
    └── paid.rs              # placené, skutečný model
sidecar/claude/src/      # sidecar v TypeScriptu
├── main.ts               # vstup: stdin, stdout a log na stderr
├── server.ts             # metody protokolu a seznam otevřených sessions
├── session.ts            # jeden rozhovor: zprávy, povolení, nástroje aplikace
├── claude.ts             # co z SDK smí aplikace použít, mění se s verzí SDK
├── history.ts            # uložený rozhovor od začátku i přes komprimace
├── rpc.ts                # JSON-RPC po řádcích, o Claudovi neví
└── testing.ts            # Host hraje v testech aplikaci, StandInClaude Clauda
sidecar/claude/tests/    # *.test.ts zadarmo, *.e2e.ts placené
```

## Vyzkoušení

K tomu, co potřebuje Aigent, je na sestavení potřeba [Bun](https://bun.sh), na běh a testy nainstalovaný Claude Code, pro skutečné odpovědi i přihlášený (`claude`, potom `/login`).

```bash
task sidecar:claude:checks     # Clauda nahrazuje skript, nic nestojí
task sidecar:claude:chat       # rozhovor v terminálu, volá skutečného Clauda
task sidecar:claude:workflow -- crates/claude_agent/src/tool.rs   # tři agenti, model haiku
```

V rozhovoru fungují `/stop`, `/model haiku`, `/threads` a `/quit`. Na povolení se odpovídá `y` nebo `n`.

## Zapojení do aplikace

```toml
# Cargo.toml v kořeni, [workspace.dependencies]
claude_agent = { path = "crates/claude_agent" }

# Cargo.toml crate, která ho používá
claude_agent = { workspace = true }
```

> [!WARNING]
> Před `cargo build` musí být program sestavený ze stejných zdrojů, jinak překlad skončí chybou. V gitu není. Úlohy Aigentu si ho vyrobí samy, před samotným `cargo` pusť `task sidecar:claude:build`.
>
> Shodu pozná `build.rs` podle součtů zdrojů v `dist/sources.sha256`, čas souboru mění i `git checkout`. Sám Bun nespouští, instaloval by balíčky i při překladu z editoru.

Async runtime crate nepotřebuje, poběží v GPUI, Tokiu i pod `block_on`. Pro celou aplikaci stačí jeden `Claude`, zvládne víc rozhovorů naráz a klony sdílejí jeden proces.

### Panel agenta

```rust
let claude = Claude::start(Settings::default()).await?;
let (session, mut events, about) = claude
    .open(Options {
        cwd: Some(project),
        system_prompt: Some(SystemPrompt::ClaudeCode { append: None }),
        include_partial_messages: true,
        asks_permission: true,
        ..Options::default()
    })
    .await?;

session.send("Co dělá tenhle projekt?").await?;

while let Some(event) = events.next().await {
    match event {
        Event::Message(message) => panel.show(message),
        Event::Permission(permission) => panel.ask(permission),
        Event::Elicitation(form) => panel.fill(form), // jen s asks_input
        Event::Withdrawn(id) => panel.forget(id),
        Event::Closed(error) => panel.end(error),
    }
}
```

- Rozhovor otevři hned s panelem, ne až s první zprávou. Claude Code startuje 0,1 až 0,5 s a uživatel pak nečeká.
- `about` nese příkazy, modely a účet ještě před první zprávou.
- `session` si nech ve stavu panelu, `events` čti v úloze na pozadí. Zahozená `Session` rozhovor ukončí.
- Konec tahu je `Message::Result`. Další zprávu jde poslat i dřív.
- Na co se Claude ptá, určuje `permission_mode`. Když ho nenastavíš, rozhodne nastavení uživatele nebo počítače. To může zvolit `auto`, které se na úpravy souborů neptá. Aplikace, která chce rozhodovat sama, nastaví `PermissionMode::Default`.
- Na povolení odpoví `allow()`, `allow_with(jiné parametry)`, `allow_always()` nebo `deny(důvod)`. Zahozené `Permission` znamená ne, takže Claude nezůstane viset.
- Otázky Clauda (`AskUserQuestion`) přijdou také jako `Permission`. Odpověz přes `allow_with` vstupem doplněným o objekt `answers`: otázka → odpověď.
- S volbou `asks_input` přijdou formuláře a odkazy MCP serverů jako `Elicitation`. Odpoví se `accept(vyplněná data)`, `open()` u odkazu nebo `decline()`. Zahozené znamená zrušeno.
- `session.cancel(id)` vezme zpět zprávu, kterou Claude ještě nezačal číst. Id vrací `send`.
- `session.context_usage()` říká, jak plný je kontext a co ho bere, z poslední odpovědi a odhadu. API se neptá.
- `session.limits()` čte limity účtu, změny chodí jako `Message::RateLimit`.
- `session.follow_task(id)` posílá konec výstupu příkazu na pozadí (posledních 8 KiB) pokaždé, když přibude. Zahoď ho po zprávě `task_notification`.
- Neznámá zpráva přijde celá jako `Message::Other` a neznámá pole jsou v `other`, novější Claude Code tedy nic nerozbije.
- Další volby SDK jdou přes `Options::other` pod svým jménem, třeba `mcpServers`.

### Workflow

```rust
#[derive(Deserialize, JsonSchema)]
struct Findings { findings: Vec<String> }

let step = |prompt: &str| claude.run::<Findings>(prompt, Options {
    cwd: Some(project.clone()),
    model: Some("haiku".to_owned()),
    tools: vec![read_ticket.clone()],
    ..Options::default()
});
let (bugs, names) = try_join!(step("Najdi chyby."), step("Najdi matoucí jména."))?;
```

- Z typu vznikne schéma výstupu a odpověď se do něj rovnou načte. `Answer` nese i cenu a id rozhovoru.
- Zahozená future krok zastaví. Když v `try_join!` jeden krok selže, ostatní skončí také.
- `Tool::new` nabídne Claudovi funkci z Rustu. Povoluje se jako `mcp__host__{jméno}` v `allowed_tools`.
- Schéma známé až za běhu, třeba načtené ze souboru, vezme `run_with_schema` a vrátí JSON, který mu určitě odpovídá:

  ```rust
  let schema: Value = serde_json::from_slice(&fs::read(path)?)?;
  let answer: Answer<Value> = claude.run_with_schema("Najdi chyby.", &schema, options).await?;
  ```

  Kořen schématu musí mít `"type": "object"` a `$ref` smí ukazovat jen dovnitř. Rozbité schéma vrátí `Error::Schema` dřív, než Claude začne. Výstup, který neodpovídá (třeba formát data, ten Claude Code nekontroluje), je `Error::Failed` s cestou k chybě. Klíčová slova, která nejsou v draftu 7, například `prefixItems` nebo vlastní `x-…`, odmítne Claude Code při startu.
- Krok, na který se někdo dívá, pustí `run_watched`: předá každou zprávu, řekne cenu i kroku, který selhal, a jde zastavit tak, že se cena dozví.
- Aby krok nezávisel na nastavení počítače, dej mu `setting_sources: Some(vec![])`, `strict_mcp_config: true` a vyjmenované `builtin_tools`.

### Úprava starší zprávy

```rust
let id = session.send("Najdi chyby").await?;
// …
session.edit(&id, "Najdi jen bezpečnostní chyby").await?;
```

Claude zapomene starou zprávu i všechno po ní a odpoví na novou. `Session` i `events` zůstávají, stejně tak model, režim, nastavení a nástroje. Id starších zpráv dá `Message::uuid()` z `conversations.messages()`. Zpráva, kterou si Claude přečetl uprostřed turnu (`Priority::Next`), tam má `is_mid_turn`.

- Co Claude právě dělá, se zastaví, i práce na pozadí. Po chybě je rozhovor takový, jaký byl.
- Soubory se nemění. Když se mají vrátit také, zavolej předtím `rewind_files(id, false)`. Změny z Bashe nevrátí a ruční úpravy přepíše.
- Id rozhovoru se nemění, až na dvě výjimky: úprava první zprávy začne nový rozhovor a úprava zprávy před komprimací pokračuje v kopii. Aktuální id vrací `session.conversation()`.
- Pravidla z `allow_always`, která platila jen pro tuhle session, se zapomenou.

### Uložené rozhovory a účty

`claude.conversations(project)` rozhovory vypíše, přečte, přejmenuje, označí, archivuje, zkopíruje a smaže. Pokračuje se volbou `resume`.

- `messages` čte od první zprávy i přes komprimace. Shrnutí, které si Claude Code napsal pro sebe, má `is_compact_summary`.
- `fork` umí kopii celou, po zprávu včetně (`Position::After`) i bez ní (`Position::Before`), a vlastní název.

Každý účet má vlastní `Claude` s proměnnou `CLAUDE_CONFIG_DIR` v `Settings::env`.

### Co se děje na disku

- Sidecar se při prvním použití rozbalí do `~/.aigent/bin/claude_agent/{verze}/claude_agent` (75 MB). Jiné verze zůstanou vedle, nepoužité 30 dní se při rozbalení nové smažou. Soubor nese čas svého sestavení: jiné sestavení stejné verze, jaké vzniká při vývoji, ho přepíše.
- Claude Code se hledá v `PATH`, `~/.local/bin`, `~/.claude/local`, `~/.bun/bin`, `/opt/homebrew/bin` a `/usr/local/bin`. Jinou cestu má `Settings::claude_code`. Když chybí, `start` vrátí `Error::NotInstalled`.

## Rychlost

`task sidecar:claude:bench`, na Apple M3:

| Co | Čas |
| --- | --- |
| start sidecaru | 13,5 ms |
| režie jednoho tahu tam a zpět | 0,07 ms |
| první start, který sidecar rozbalí | 0,15 až 0,3 s |

Sidecar se překládá volbou `--aot` rovnou do strojového kódu, bez ní startuje 60 ms a má 140 MB místo 75. Bun ji označuje za experimentální, proto testy protokolu běží i proti hotovému programu. Kdyby zlobila, v `sidecar/claude/Taskfile.yml` ji nahradí `--bytecode --format=esm` (start 22 ms).

## Testy

| Příkaz | Co pustí | Cena |
| --- | --- | --- |
| `task sidecar:claude:checks` | formát, `phcs` a obě skupiny níž | zadarmo |
| `task sidecar:claude:checks:commit` | typy a testy TypeScriptu, přísnější lint crate | zadarmo |
| `task sidecar:claude:checks:merge` | testy protokolu proti sestavenému sidecaru, testy crate a jejich pokrytí | zadarmo |
| `task test -- -p claude_agent` | jen testy crate | zadarmo |
| `task sidecar:claude:phcs` | společné kontroly z balíčku `@ph/phcs` | zadarmo |
| `task sidecar:claude:mutants` | vkládá do kopie TypeScriptu drobné chyby a vypíše ty, které testy nezachytily, trvá desítky minut | zadarmo |
| `task sidecar:claude:checks:transcripts` | typy na všech rozhovorech uložených v tomhle počítači, vypíše jen počty a místa chyb | zadarmo |
| `task sidecar:claude:e2e` | skutečný Claude přes sidecar i crate, model `haiku`, effort `low` | placené |

- Obě skupiny pouští git hooky Aigentu a přeskočí je, když se v `sidecar/claude/` nic nezměnilo. Co kdy běží, je v [docs/architecture/testing.md](../../docs/architecture/testing.md).
- Pokrytí musí být v TypeScriptu aspoň 90 % každého souboru, v Rustu 97 % řádků.
- `StandInClaude` v `src/testing.ts` je i program: SDK v testech pouští ten soubor místo `claude`. Co má udělat, říká první slovo zprávy.
- `crates/claude_agent/tests/real.rs` pouští nainstalovaný Claude Code proti API na localhostu, s vlastní složkou nastavení a falešným klíčem. Ověřuje průběžný text, nástroje, povolení, otázky, přerušení, uložení, subagenty i úlohy na pozadí. Každá zpráva, kterou Claude Code pošle, se musí vejít do typů a nic neztratit.
- `crates/claude_agent/tests/samples/` má od každého tvaru zprávy jeden příklad: `stored.jsonl` z uložených rozhovorů, `live.jsonl` z nahrávek ve `var/live`. Vyrobí je `task sidecar:claude:samples`. Texty a čísla jsou nahrazené a zůstávají jen názvy, které jsou ve veřejných typech SDK. Hlídá to test.
- Po aktualizaci Claude Code pusť `task sidecar:claude:checks` a `task sidecar:claude:checks:transcripts`. Když se objeví nový tvar, přidá ho `task sidecar:claude:samples`.
- Testy se skutečným Claude Code nečtou spravované nastavení počítače (`/Library/Application Support/ClaudeCode`). Platí totiž pro každý Claude Code a jeho hooky a režimy by měnily výsledky.
- Placené testy se samy nikdy nepustí: v TypeScriptu mají příponu `*.e2e.ts`, v Rustu `#[ignore]`.

Společné kontroly dodává balíček `@ph/phcs` ze `~/code/packages/phcs`: lint, reuse-principle, knip, jscpd, dependency-cruiser a tvar složek. Pouští se jen ručně, git hooky je vynechávají. Jen jednu pustí například `task sidecar:claude:phcs -- knip`, opravy lintu `task sidecar:claude:phcs -- lint --fix`. Výjimky projektu jsou v `eslint.config.ts`, formát a pokrytí nastavuje `bunfig.toml`. Rust má formát celého Aigentu.

Novou verzi nainstaluje ve složce `sidecar/claude/` příkaz `bun add --dev --exact @ph/phcs@{verze}`. Je v lokálním registru Verdaccio, který při tom musí běžet: `task registry` ve složce balíčku. Jednou stažená verze zůstane v cache Bunu a další instalace, i v novém worktree, registr nepotřebují. Po smazání cache (`bun pm cache rm`) ho jednou zase potřebují, jinak instalace a s ní commit skončí chybou `ConnectionRefused`.

## Protokol

Vnitřní věc mezi crate a sidecarem, aplikace ho nevidí. JSON-RPC 2.0, jedna zpráva na řádek, UTF-8. Na stdout jde jen protokol, log a stderr Clauda jdou na stderr. Sidecar skončí, když aplikace zavře stdin, a ukončí přitom všechny sessions.

### Crate → sidecar

| Metoda | Parametry | Výsledek |
| --- | --- | --- |
| `initialize` | `{ protocolVersion: 1 }` | `{ protocolVersion, version, sdkVersion }` |
| `session/open` | `{ session, options?, tools?, asksPermission?, asksInput? }` | `commands`, `models`, `account` a další z SDK |
| `session/send` | `{ session, content, uuid?, priority? }` | `{ uuid }`, jakmile je zpráva ve frontě |
| `session/call` | `{ session, method, args? }` | výsledek metody `Query` |
| `session/close` | `{ session }` | `null`, až Claude skončí |
| `sdk/call` | `{ method, args? }` | výsledek funkce SDK |

- `session` je jméno, které si zvolí aplikace. Id rozhovoru je `session_id` ve zprávách a předává se ve volbě `resume`.
- `options` jsou [Options z SDK](https://platform.claude.com/docs/en/agent-sdk/typescript#options). Funkce přes JSON neprojdou, takže `hooks`, `canUseTool` a podobné sidecar odmítne. Hooky jde zapsat jako příkazy v nastavení Claude Code. `env` se přidá k prostředí sidecaru.
- `tools` je pole `{ name, description, inputSchema }`, kde `inputSchema` je JSON Schema objektu.
- Bez `asksPermission` se nikdo neptá a co by potřebovalo povolení, je zakázané.
- Povolené metody pro `session/call` jsou v `callQuery` v `src/claude.ts`: třeba `interrupt`, `setModel`, `setPermissionMode`, `stopTask`, `rewindFiles` nebo `getContextUsage`.
- `cancelAsyncMessage` a `getTaskOutput` v typech SDK chybí, i když je má. Že po aktualizaci nezmizely, hlídá test.
- `readHistory` a `readSubagents` nejsou z SDK, jsou v `src/history.ts`. Ke zprávám přidají `tool_use_result` nástrojů, které změnily soubor: SDK ho z uložených rozhovorů vynechává.
- Povolené funkce pro `sdk/call` jsou v `callFunction` v `src/claude.ts`: třeba `listSessions`, `getSessionMessages`, `renameSession` nebo `forkSession`.

### Sidecar → crate

| Metoda | Druh | Parametry | Odpověď |
| --- | --- | --- | --- |
| `session/message` | oznámení | `{ session, message }`, `message` je `SDKMessage` | |
| `session/closed` | oznámení | `{ session, error? }`, jen když se session otevřela | |
| `session/permission` | požadavek | `{ session, toolName, input, toolUseID, suggestions?, … }` | `PermissionResult` z SDK |
| `session/elicitation` | požadavek | `{ session, serverName, message, mode?, url?, requestedSchema?, … }` | `{ action, content? }` |
| `session/tool` | požadavek | `{ session, name, input }` | `{ text, isError? }` |
| `$/cancelRequest` | oznámení | `{ id }`: na tenhle požadavek už neodpovídej | |

### Chyby

| Kód | Význam |
| --- | --- |
| `-32700`, `-32600` | Řádek není JSON nebo zpráva JSON-RPC |
| `-32601` | Neznámá nebo nepovolená metoda |
| `-32602` | Špatné parametry nebo jiná verze protokolu |
| `-32000` | Operace selhala, důvod je v `message` |
| `-32001` | Neznámá nebo už zavřená session |

## Verze

Verze programu je jen v `package.json`. Každý commit, který mění `src/`, `package.json` nebo `bun.lock`, ji musí zvýšit, hlídá to `sidecar:claude:checks:version` před commitem. Crate si ji přečte při překladu a program ji řekne v odpovědi na `initialize`. Když se liší, `Claude::start` skončí chybou `Error::Version`.

## Aktualizace SDK

Verze SDK je připnutá v `package.json` a opsaná v `sdkVersion` v `src/claude.ts`, shodu hlídá test. Po změně pusť `task sidecar:claude:checks`: TypeScript ohlásí metodu, která z SDK zmizela. Pak pusť `task sidecar:claude:e2e`, protože `StandInClaude` napodobuje jen část skutečného Clauda.
