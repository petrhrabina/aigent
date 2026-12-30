# Prediction model `phpilot` pro doplňování kódu.

Bun server mezi Zed IDE a modelem v Ollama providerovi,
který ukládá dataset přijatých a zamítnutých predikcí pro pozdější dotrénování modelu.

---

1. TypeScript, Bun runtime, `bun lint` jako lint guard, `bun fmt` jako format fixer (konfigurace v `bunfig.toml`).
2. @Taskfile.yml job runner

---

## Commitment

Každá tvá práce, kterou uživatel požadoval, musí být odevzdaná pouze a jenom pomocí `task commit MESSAGE=".."`,
kde v MESSAGE je label, který krátkou stručnou formou popíše práci, kterou odevzdáváš.
Commit projde jen při green `task test` (fix, bun lint, bun fmt, tsc, testy s pokrytím); po green se před commitem restartuje server s novým kódem (kontejner `phpilot` z `compose.yml`).
Při red se nic necommitne, server se nerestartuje a práce není odevzdaná.

## Server

Server běží jen v Docker kontejneru (`compose.yml`): `task server:up`, `server:down`, `server:status`, `server:restart`.
`phpilot serve` a `phpilot server up` mimo kontejner (bez `PHPILOT_CONTAINER=1`) skončí chybou.
Ollama (aplikace s GPU) a llama-server běží na Macu, kontejner na ně volá přes `host.docker.internal` (`PHPILOT_OLLAMA_URL`, `PHPILOT_LLAMA_SERVER_URL`).
