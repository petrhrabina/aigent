import { MAX_LINES, MAX_WIDTH, type Kind } from "../project/project.ts";
import { has, type RuleEntry } from "../rule.ts";
import schema from "./schema.json";

const TASKFILES: Kind[] = ["taskfile", "included"];

/** Zkratky v selektorech: `TASK` je 1 úloha, `PAIR(x)` položka s klíčem x a `SECRET` název tajného údaje. */
const expand = (selector: string): string =>
  selector
    .replace(/\bTASK\b/gu, "Program > YAMLDocument > YAMLMapping > PAIR(tasks) > YAMLMapping > YAMLPair")
    .replace(/PAIR\(SECRET\)/gu, "YAMLPair[key.value=/(?:^|_)(?:TOKEN|SECRET|PASSWORD|PASSWD|API_KEY|PRIVATE_KEY|ACCESS_KEY)$/u]")
    .replace(/PAIR\((\/.*?\/)\)/gu, "YAMLPair[key.value=$1]")
    .replace(/PAIR\(([\w]+)\)/gu, "YAMLPair[key.value='$1']");

const COMMAND_TEXT = ":matches(PAIR(/^(?:cmd|defer)$/) > YAMLScalar.value, PAIR(cmds) > YAMLSequence > YAMLScalar, TASK > YAMLScalar.value, TASK > YAMLSequence > YAMLScalar)";
const FIRST = ["desc", "summary", "run", "deps", "internal", "requires", "platforms", "prompt", "sources", "generates"];
/** Všechny klíče kromě vyjmenovaných, podle abecedy. `ignore` by v tomhle pluginu nehlídalo ani to, za čím jsou. */
const except = (...keys: string[]): object => ({ keyPattern: `^(?!(?:${keys.join("|")})$)`, order: { type: "asc" } });
const KEY_ORDER = [
  { pathPattern: "^tasks\\.[^.]+$", order: [...FIRST, except(...FIRST, "cmd", "cmds"), "cmd", "cmds"] },
  { pathPattern: "^$", order: ["version", "includes", except("version", "includes", "vars", "env", "dotenv", "tasks"), "vars", "env", "dotenv", "tasks"] },
];

const TABLE: Record<string, RuleEntry> = {
  // Hotová pravidla
  "max-lines": {
    kinds: TASKFILES, options: (kind) => [{ max: MAX_LINES[kind] }],
    what: "Soubor má víc řádků, než je limit.",
    fix: "Odeber to nejméně důležité: co agent najde v kódu, co ohlídá nástroj a co je i jinde. Úlohy, které nepotřebuje většina sessions, přesuň do vloženého Taskfile podle tématu. Program přesuň do skriptu.",
  },
  "yml/max-len": {
    kinds: TASKFILES, options: () => [{ code: MAX_WIDTH, comments: MAX_WIDTH }],
    what: "Řádek je delší než limit.",
    fix: "Zkrať větu: odeber vysvětlení, příklad nebo vedlejší informaci. Zalomit řádek bez zkrácení věty není oprava. Dlouhý příkaz rozděl do `vars`.",
  },
  "schema/no-invalid": {
    kinds: TASKFILES, options: () => [{ useSchemastoreCatalog: false, schemas: [{ fileMatch: ["**/*.yml", "**/*.yaml"], schema }] }],
    what: "Taskfile neodpovídá oficiálnímu schématu.",
    fix: "Klíč nebo hodnota neexistuje, nebo je na špatném místě. Najdi správný zápis v dokumentaci Task, nehádej ho.",
  },
  "yml/sort-keys": {
    kinds: TASKFILES, options: () => [...KEY_ORDER],
    what: "Klíče úlohy nebo kořenové sekce nejsou ve správném pořadí.",
    fix: "Opraví `--fix`, když to nebrání kotvě YAML. Začíná se desc, summary, run, deps, internal, requires, platforms, prompt, sources, generates, potom jsou ostatní klíče podle abecedy a poslední je `cmd` nebo `cmds`.",
  },
  "yml/indent": {
    kinds: TASKFILES, options: () => [2],
    what: "Odsazení nejsou 2 mezery.",
    fix: "Opraví `--fix`.",
  },
  "yml/no-multiple-empty-lines": {
    kinds: TASKFILES, options: () => [{ max: 1, maxBOF: 0, maxEOF: 0 }],
    what: "Víc prázdných řádků za sebou.",
    fix: "Opraví `--fix`.",
  },
  // Zákazy podle selektoru
  "task-internal": {
    kinds: TASKFILES, select: ["TASK > YAMLMapping:has(> PAIR(internal)[value.value=true]):has(> PAIR(desc))", "TASK > YAMLMapping:not(:has(> PAIR(internal)[value.value=true])):not(:has(> PAIR(summary)))", "TASK > :matches(YAMLScalar, YAMLSequence).value"],
    what: "Není jasné, jestli je úloha pro samostatné spuštění.",
    fix: "Úloha pro samostatné spuštění má `desc` i `summary` a nemá `internal`. Úloha, kterou volají jen jiné úlohy, má `internal: true` a nemá `desc`, vysvětlení smí mít v `summary`. Interní úloha nejde spustit z příkazové řádky.",
  },
  "task-desc": {
    kinds: TASKFILES, select: ["TASK > YAMLMapping:has(> PAIR(summary)):not(:has(> PAIR(internal)[value.value=true])):not(:has(> PAIR(desc)))", ...has(["TASK > YAMLMapping > PAIR(desc) > YAMLScalar"], /^.{51}/su)],
    what: "`desc` veřejné úlohy chybí, nebo má víc než 50 znaků.",
    fix: "Napiš krátké technické vysvětlení, co úloha udělá: `Nainstaluje nástroje`.",
  },
  "task-summary": {
    kinds: TASKFILES, select: has(["TASK > YAMLMapping > PAIR(summary) > YAMLScalar"], /^\s*[^\n]*\n[^\n]*\n\s*\S/u, /\S[^\n]*\n\s*\n\s*\S/u, /[^\n]{101}/u),
    what: "`summary` nemá nejvýš 2 řádky po 100 znacích bez prázdných řádků.",
    fix: "U veřejné úlohy napiš, proč se spouští samostatně, u interní, co dělá. Když se to nevejde, vyber to nejdůležitější. Delší návod má vypsat sám skript.",
  },
  "task-name": {
    kinds: TASKFILES, select: ["TASK > YAMLScalar.key[value!=/^[a-z0-9*]+(?:[-:][a-z0-9*]+)*$/u]"],
    what: "Název úlohy není v kebab-case.",
    fix: "Použij malá písmena a pomlčky, jmenný prostor odděl dvojtečkou: `docker:build-image`. Oprav i všechna volání.",
  },
  "task-var-name": {
    kinds: TASKFILES, select: ["PAIR(vars) > YAMLMapping > YAMLPair > YAMLScalar.key[value!=/^[A-Z][A-Z0-9_]*$/u]"],
    what: "Název proměnné není velkými písmeny.",
    fix: "Přejmenuj ji na `UPPER_CASE` i ve všech šablonách.",
  },
  "task-long-block": {
    kinds: TASKFILES, select: has([COMMAND_TEXT], /(?:[^\n]*\S[^\n]*\n\s*){5}\S/u),
    warn: true,
    what: "Blok příkazů má víc než 5 řádků.",
    fix: "Rozděl ho na jednotlivé `cmds`. Skutečný program přesuň do skriptu v jazyce projektu.",
  },
  "task-shell-comment": {
    kinds: TASKFILES, select: has([COMMAND_TEXT], /^\s*#(?!!)/mu),
    what: "Komentář uvnitř příkazu.",
    fix: "Smaž ho ručně, je součástí příkazu. Důležité napiš do `summary` úlohy.",
  },
  "task-precondition": {
    kinds: TASKFILES, select: ["PAIR(preconditions) YAMLSequence > YAMLScalar", "PAIR(preconditions) YAMLSequence > YAMLMapping:not(:has(> PAIR(msg)))"],
    warn: true,
    what: "`preconditions` nemá `msg`.",
    fix: "Napiš do `msg`, co má člověk udělat.",
  },
  "task-secret": {
    kinds: TASKFILES, select: ["PAIR(/^(?:vars|env)$/) > YAMLMapping > PAIR(SECRET) > YAMLScalar.value[value=/^[^{$]+$/u]", "PAIR(vars) > YAMLMapping > PAIR(SECRET) > YAMLMapping:has(> PAIR(sh)):not(:has(> PAIR(secret)[value.value=true]))"],
    what: "Tajný údaj je v Taskfile, nebo se vypisuje do logu.",
    fix: "Hodnotu čti z prostředí nebo ze správce hesel. Proměnné se `sh` přidej `secret: true`.",
  },
  "task-dotenv": {
    kinds: ["included"], select: ["Program > YAMLDocument > YAMLMapping > PAIR(dotenv)"],
    what: "`dotenv` ve vloženém Taskfile.",
    fix: "Patří jen do kořenového Taskfile.",
  },
  // Vlastní pravidla, kód je v checks.ts
  "task-comment": {
    kinds: TASKFILES,
    what: "Taskfile má komentář. Povolený je jen odkaz na schéma na prvním řádku.",
    fix: "Smaže ho `--fix` a jeho text vypíše. Co z něj je opravdu potřeba, napiš do `desc` nebo `summary` úlohy, které se týká. Když se to nevejde, zkrať to nebo vyber jen to nejdůležitější. Komentář uvnitř příkazu smaž ručně.",
  },
  "task-default": {
    kinds: TASKFILES,
    what: "První úloha v `tasks` není `default`.",
    fix: "Dej na začátek `default`, který úlohy vypíše: `cmd: task --list`.",
  },
  "task-order": {
    kinds: TASKFILES,
    what: "Veřejná úloha je až za interní.",
    fix: "Opraví `--fix`, když to nebrání kotvě YAML. Nejdřív jsou úlohy pro samostatné spuštění, za nimi interní.",
  },
  "task-gap": {
    kinds: TASKFILES,
    what: "Mezi úlohami a sekcemi je 1 prázdný řádek, mezi klíči úlohy žádný a šablona nemá mezery: `{{.VAR}}`.",
    fix: "Opraví `--fix`.",
  },
  "task-template": {
    kinds: TASKFILES,
    what: "Mezi úlohami a sekcemi je 1 prázdný řádek, mezi klíči úlohy žádný a šablona nemá mezery: `{{.VAR}}`.",
    fix: "Opraví `--fix`.",
  },
  "task-cmd": {
    kinds: TASKFILES,
    what: "`cmds` má méně než 2 položky.",
    fix: "Jediný příkaz zapiš jako `cmd: task --list`. Platí i pro volání: `cmd: { task: nazev, vars: { X: a } }`.",
  },
  "task-unused": {
    kinds: TASKFILES,
    what: "Interní úlohu nic nevolá a z příkazové řádky nejde spustit.",
    fix: "Smaž ji. Když se má spouštět samostatně, dej jí `desc` a `summary` a odeber `internal`.",
  },
  "task-var-unused": {
    kinds: TASKFILES,
    what: "Proměnnou z `vars` žádný Taskfile nečte.",
    fix: "Smaž ji. Když ji měl číst příkaz, oprav v něm název. Do shellu se `vars` nepřenáší, proměnná prostředí patří do `env`.",
  },
  "task-include": {
    kinds: TASKFILES,
    what: "Nebezpečný nebo neplatný `includes`.",
    fix: "Vzdálený soubor spouští cizí kód, připni ho přes `checksum`. `dotenv` patří jen do hlavního Taskfile. Soubor v `taskfiles/` bez `includes` nikdo nespustí, vlož ho, nebo smaž.",
  },
  "task-ref": {
    kinds: TASKFILES,
    what: "Volaná úloha neexistuje.",
    fix: "Oprav název v `deps` nebo `task:`.",
  },
  "task-list-ref": {
    kinds: TASKFILES,
    what: "Seznam se předává šablonou, takže z něj bude text.",
    fix: "Předej ho jako `X: { ref: .SEZNAM }`.",
  },
  "task-var-shadow": {
    kinds: TASKFILES,
    what: "Konstanta ve `vars` úlohy přepíše hodnotu od volajícího.",
    fix: "Přesuň ji do globálních `vars`, nebo použij `X: '{{.X | default \"hodnota\"}}'`.",
  },
  "task-label": {
    kinds: TASKFILES,
    what: "Úloha se `sources` se volá s proměnnými, ale nemá `label`.",
    fix: "Varianty sdílejí 1 otisk a navzájem se přeskočí. Doplň `label: nazev-{{.X}}` a výstup zvlášť pro každou variantu.",
  },
  "task-run-once": {
    kinds: TASKFILES,
    what: "Společná příprava se v jednom běhu spustí víckrát.",
    fix: "Doplň k ní `run: once`.",
  },
  "task-shell": {
    kinds: TASKFILES,
    what: "Shell dělá to, na co má Task vlastní zápis.",
    fix: "Nahraď ho zápisem uvedeným u nálezu.",
  },
  "task-shell-logic": {
    kinds: TASKFILES,
    warn: true,
    what: "V příkazu je logika, na kterou má Task nejspíš vlastní zápis.",
    fix: "Nahraď ji zápisem uvedeným u nálezu. Nech ji, jen když žádný zápis Task nedělá totéž.",
  },
  "task-var-shell": {
    kinds: TASKFILES,
    what: "Záměna `vars` a `env`.",
    fix: "`vars` nejsou v shellu, čti je jako `{{.X}}`. `env` úlohy není v šablonách, čti ho jako `$X`.",
  },
  "task-dead-path": {
    kinds: TASKFILES,
    what: "Příkaz spouští soubor, který neexistuje.",
    fix: "Oprav cestu, nebo úlohu smaž.",
  },
  "task-repeat": {
    kinds: TASKFILES,
    what: "Stejné `$(…)` je ve víc příkazech.",
    fix: "Dej ho do proměnné `NAZEV: { sh: … }` u každé úlohy, která ji používá.",
  },
  "task-duplicate": {
    kinds: TASKFILES,
    what: "Stejný příkaz, nebo příkaz se stejnými prvními 3 částmi, je na víc místech.",
    fix: "Udělej z něj 1 úlohu s `internal: true` a rozdíly předávej přes `vars`. Ostatní úlohy se z ní skládají přes `task:`. `env` volající úlohy se do volané nepřenáší, předej ho taky přes `vars`.",
  },
  "task-twins": {
    kinds: TASKFILES,
    warn: true,
    what: "Úlohy se liší jen jedním slovem.",
    fix: "Pro pevný seznam udělej 1 úlohu s `internal: true` a `vars`. Pro otevřený seznam použij zástupný název `'build:*'` a `.MATCH`.",
  },
  "task-global-sh": {
    kinds: TASKFILES,
    warn: true,
    what: "Globální proměnná se `sh` se vyhodnotí při každé úloze, i když ji potřebuje jen menšina.",
    fix: "Přesuň ji do `vars` úloh, které ji používají. Stejný příkaz se v 1 běhu spustí jen jednou.",
  },
  // Nálezy ze zkoušky úloh v dry-run.ts
  "task-cycle": {
    kinds: TASKFILES,
    what: "Úlohy se volají dokola.",
    fix: "Přeruš kruh: společný krok dej do vlastní úlohy s `internal: true`, kterou volají obě.",
  },
  "task-undefined": {
    kinds: TASKFILES,
    what: "Šablona čte proměnnou, kterou žádný Taskfile nenastavuje. Task místo ní tiše dosadí prázdný text.",
    fix: "Oprav překlep. Vstup z příkazové řádky zapiš do `requires`, nepovinný čti jako `{{.X | default \"hodnota\"}}`.",
  },
  "task-dry": {
    kinds: TASKFILES,
    what: "Task úlohu nesestaví, takže skončí chybou při každém spuštění.",
    fix: "Oprav místo z hlášení Task. Povinný vstup volané úlohy předej přes `vars`, nebo ho dej i do `requires` té, která ji volá.",
  },
  "task-syntax": {
    kinds: TASKFILES,
    what: "Shell, který je v Task, výsledný příkaz nepřečte.",
    fix: "Oprav zápis, hlavně uvozovky a konce bloků. U nálezu je příkaz po dosazení proměnných.",
  },
  "task-cargo": {
    kinds: TASKFILES,
    what: "Příkaz `cargo` jmenuje crate, program nebo profil, který ve workspace není.",
    fix: "Oprav název podle Cargo.toml. Když už ta část není, smaž i úlohu.",
  },
  "task-rerun": {
    kinds: TASKFILES,
    warn: true,
    what: "Jedno spuštění pustí stejný příkaz víckrát.",
    fix: "Přípravě dej `run: once`, jinak volání navíc smaž. Nech ho, jen když se mezi běhy změní to, co příkaz čte.",
  },
  "task-same": {
    kinds: TASKFILES,
    warn: true,
    what: "Dvě úlohy mají po dosazení proměnných úplně stejný příkaz.",
    fix: "Nech ho v 1 úloze a z druhé ji zavolej přes `task:`.",
  },
};

/** Všechna pravidla pro Taskfile. */
export const TASKFILE_RULES: Record<string, RuleEntry> = Object.fromEntries(
  Object.entries(TABLE).map(([name, entry]) => [name, entry.select ? { ...entry, select: entry.select.map(expand) } : entry]),
);
