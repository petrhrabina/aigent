import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, posix } from "node:path";
import type { FileFinding, Project } from "../project/project.ts";
import { cargoProblems, readWorkspace } from "./cargo.ts";
import { edges, findCycles, findEntry, findUndefined, matches, readEntries, type Entry } from "./graph.ts";
import { GLOBALS, neutralize, PLACEHOLDER, PROBE } from "./neutralize.ts";
import { dict, list, parseYaml, tasksOf, type Dict } from "./parse.ts";
import { call, cleanEnv, inParallel, inTemp, type Output } from "./process.ts";

/**
 * Zkouška úloh bez spuštění jediného příkazu.
 *
 * `task --dry` příkazy jen vypíše, ale `sh` u proměnných, `status`, `preconditions` a `if` opravdu spouští. Proto běží nad
 * upravenou kopií všech Taskfile v dočasné složce: tahle místa jsou v ní přepsaná na obyčejné příkazy, které `--dry` taky jen vypíše.
 * I při `--dry` Task založí složku z `dir`, proto v kopii zůstane jen ta, která už existuje.
 * Vypsané příkazy potom přečte sám Task s `set: [noexec]`, který je rozebere a nespustí.
 */

export interface DryResult {
  findings: FileFinding[];
  /** Kolik úloh Task sestavil. */
  checked: number;
  /** Úlohy, u kterých se výsledek bez skutečných hodnot nedá poznat, a proč. */
  skipped: string[];
}

interface Command {
  task: string;
  text: string;
  probe: boolean;
}

/** Příkazy z výpisu `task --dry`. Víceřádkový pokračuje až do dalšího `task: [`. */
export function readCommands(output: string): Command[] {
  const out: Command[] = [];
  for (const line of output.split("\n")) {
    const start = /^task: \[([^\]]+)\] (.*)$/u.exec(line);
    if (start) out.push({ task: start[1], text: start[2], probe: false });
    else if (out.length && !/^(?:task|template): /u.test(line)) out[out.length - 1].text += `\n${line}`;
  }
  return out.map(({ task, text }) => {
    const probe = text.startsWith(PROBE);
    return { task, probe, text: (probe ? text.slice(PROBE.length) : text).trim() };
  });
}

/** Poslední věta chyby, bez řetězu volajících. */
function readError(output: string): { task: string | undefined; note: string } {
  const line = output.split("\n").findLast((row) => /^(?:task|template|yaml|err)\b.*:/u.test(row) && !/^task: \[/u.test(row)) ?? output.trim();
  return { task: [...line.matchAll(/Failed to run task "([^"]+)"/gu)].at(-1)?.[1], note: line.replace(/^.*Failed to run task "[^"]+": /u, "").replace(/^task: /u, "") };
}

/** Parametry pro povinné vstupy: první povolená hodnota, jinak náhradní. */
function inputs(full: Dict, fake: Set<string>): string[] {
  return list(dict(full.requires).vars).map((item) => {
    const name = String(dict(item).name ?? item);
    const allowed = dict(item).enum;
    if (!Array.isArray(allowed)) fake.add(name);
    return `${name}=${Array.isArray(allowed) ? String(allowed[0]) : PLACEHOLDER}`;
  });
}

/** Opakování těchto příkazů nic nestojí a nic neznamená. */
const TRIVIAL = /^(?:mkdir|rm|mv|cp|cd|echo|printf|test|\[|true|exit|touch|open)\b/u;

/** Co Task sestaví z každé veřejné úlohy, aniž by cokoliv spustil. */
export interface Snapshot {
  entries: Entry[];
  cycles: string[][];
  /** Proměnné, které mají jen náhradní hodnotu. */
  fake: Set<string>;
  outputs: { entry: Entry | undefined; name: string; code: number | null; text: string }[];
}

/** Sestaví každou veřejnou úlohu nad kopií Taskfile. Obsah bere z `project`, takže jde zkusit i změna, která na disku ještě není. */
export const snapshot = (root: string, project: Project): Promise<Snapshot> =>
  inTemp(async (copy) => {
    const entries = readEntries(project);
    const cycles = findCycles(entries);
    const fake = new Set<string>();
    const env = cleanEnv(copy);
    const files = new Map(tasksOf(project).files.map((use) => [use.file, use]));
    for (const use of files.values()) {
      const path = join(copy, use.file);
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, Bun.YAML.stringify(neutralize(parseYaml(project.read(use.file)) ?? {}, use, root, project, fake), null, 2));
    }

    // Kruh by Task volal tisíckrát a s `run: once` by se zasekl.
    const inCycle = new Set(cycles.flat());
    const reaches = (entry: Entry, seen = new Set<Entry>()): boolean => {
      if (inCycle.has(entry.name)) return true;
      if (seen.has(entry)) return false;
      seen.add(entry);
      return edges(entry).some(({ name }) => entries.some((other) => matches(other, name, entries) && reaches(other, seen)));
    };
    const runs = [
      ...entries.filter((entry) => entry.full.internal !== true && !(cycles.length && reaches(entry))).map((entry) => ({ entry, name: entry.name.replaceAll("*", PLACEHOLDER), args: inputs(entry.full, fake) })),
      ...[...files.values()].filter((use) => JSON.stringify(parseYaml(project.read(use.file)) ?? {}).includes('"sh"')).map((use) => ({ entry: undefined, name: use.prefix + GLOBALS, args: [] })),
    ];
    // Proměnná sestavená z náhradní hodnoty je taky náhradní.
    const derived = tasksOf(project).files.flatMap(({ file }) => [...project.read(file).matchAll(/^\s*['"]?([A-Z][A-Z0-9_]*)['"]?:\s*(.*\.[A-Z].*)$/gmu)]);
    for (let size = -1; size !== fake.size; ) {
      size = fake.size;
      for (const [, name, value] of derived) if ([...value.matchAll(/\.([A-Z][A-Z0-9_]*)/gu)].some(([, used]) => fake.has(used))) fake.add(name);
    }

    const task = ["task", "--taskfile", join(copy, "Taskfile.yml"), "--dir", root, "--dry", "--yes", "--force", "--color=false", "--concurrency", "1"];
    const outputs = await inParallel(runs, async ({ entry, name, args }) => {
      const { code, text } = await call([...task, name, ...args], root, env);
      // Cesta ke kopii je pokaždé jiná, pravá je v projektu.
      return { entry, name, code, text: text.replaceAll(copy, root) };
    });
    return { entries, cycles, fake, outputs };
  });

/** Příkazy každé veřejné úlohy k porovnání. Pořadí souběžných `deps` je náhodné, proto jsou seřazené. */
export const commandsOf = ({ outputs }: Snapshot): Map<string, string> =>
  new Map(outputs.filter(({ entry }) => entry).map(({ name, code, text }) => {
    const commands = readCommands(text).filter(({ probe }) => !probe).map(({ task, text: cmd }) => `[${task}] ${cmd}`);
    return [name, JSON.stringify([code, commands.sort()])];
  }));

/** Vyzkouší všechny Taskfile projektu. Nic z nich nespustí a do projektu nezapíše. `done` je hotová zkouška stejného obsahu. */
export async function dryRun(root: string, project: Project, done?: Snapshot): Promise<DryResult> {
  const { entries, cycles, fake, outputs } = done ?? (await snapshot(root, project));
  const found: FileFinding[] = [];
  const skipped: string[] = [];
  const add = (rule: string, file: string, row: number, note: string): void => {
    found.push({ rule, file, line: row + 1, excerpt: note.replace(/\s+/gu, " ").slice(0, 200) });
  };
  const at = (rule: string, entry: Entry | undefined, note: string): void => add(rule, entry?.use.file ?? "Taskfile.yml", entry?.row ?? 0, note);

  for (const cycle of cycles) at("task-cycle", findEntry(entries, cycle[0]), cycle.join(" → "));
  for (const { file, row, name } of findUndefined(project)) add("task-undefined", file, row, `.${name}`);

  const errors = new Set<string>();
  const commands: Command[] = [];
  const repeated = new Map<string, { entry: Entry; size: number; count: number }>();
  for (const { entry, name, code, text } of outputs) {
    const own = readCommands(text);
    commands.push(...own);
    if (code !== 0) {
      const error = readError(text.replaceAll(`${root}/`, ""));
      if (name.endsWith(GLOBALS) && code === 200) continue;
      const gone = /Task "([^"]+)" does not exist/u.exec(error.note)?.[1];
      const caller = findEntry(entries, error.task ?? name);
      // Jméno napsané přímo v souboru už ohlásil `task-ref`.
      if (gone !== undefined && ([...tasksOf(project).unknown].some((prefix) => gone.startsWith(prefix)) || (caller && edges(caller).some((edge) => edge.name === gone)))) continue;
      const guessed = code === null || code === 204 || [...error.note.matchAll(/\.([A-Z][A-Z0-9_]*)/gu)].some(([, used]) => fake.has(used)) || (code === 1 && !error.note.startsWith("template:"));
      if (guessed) skipped.push(`${name} (${code === null ? "bez odpovědi" : error.note.replace(/\s+/gu, " ").slice(0, 120)})`);
      else if (!errors.has(error.note)) {
        errors.add(error.note);
        at("task-dry", caller ?? entry, `${name}: ${error.note}`);
      }
      continue;
    }
    if (!entry) continue;
    const counts = new Map<string, number>();
    for (const command of own) if (!command.probe && !TRIVIAL.test(command.text)) counts.set(`${command.task}\n${command.text}`, (counts.get(`${command.task}\n${command.text}`) ?? 0) + 1);
    for (const [key, count] of counts) {
      const best = repeated.get(key);
      if (count > 1 && (!best || own.length < best.size)) repeated.set(key, { entry, size: own.length, count });
    }
  }
  for (const [key, { entry, count }] of repeated) at("task-rerun", entry, `${entry.name}: ${count}× ${key.replace(/^(.*)\n/u, "[$1] ")}`);

  const unique = [...new Map(commands.filter(({ text }) => text !== "").map((command) => [`${command.task}\n${command.text}`, command])).values()];
  await inTemp((folder) => checkSyntax(unique, folder, cleanEnv(folder), (command, note) => at("task-syntax", findEntry(entries, command.task), `${command.task}: ${note}, \`${command.text}\``)));

  const workspace = unique.some(({ text }) => /\bcargo\b/u.test(text)) && project.files.has("Cargo.toml") ? await readWorkspace(root, project, cleanEnv(tmpdir())) : null;
  const same = new Map<string, Command>();
  for (const command of unique) {
    const entry = findEntry(entries, command.task);
    const own = String(entry?.full.dir ?? ".");
    const dir = posix.join(entry?.use.dir ?? "?", own);
    if (workspace && (dir === "." || !project.files.has(posix.join(dir, "Cargo.toml")))) for (const problem of cargoProblems(command.text, workspace)) at("task-cargo", entry, `${command.task}: ${problem}`);
    if (command.probe || TRIVIAL.test(command.text)) continue;
    // Jiné prostředí dělá z příkazu jiný příkaz a úloha s CLI_ARGS dostane od člověka jiné argumenty.
    const key = JSON.stringify([dir, entry?.full.env, JSON.stringify(entry?.full ?? {}).includes(".CLI_ARGS"), command.text]);
    const first = same.get(key);
    if (!first) same.set(key, command);
    else if (findEntry(entries, first.task) !== entry) at("task-same", entry, `${command.task}, ${first.task}: ${command.text}`);
  }
  return { findings: found, skipped, checked: outputs.filter(({ entry, code }) => entry && code === 0).length };
}

/** Příkazy přečte Task s `noexec`: rozebere je stejný parser jako při běhu, ale nespustí nic. */
async function checkSyntax(commands: Command[], folder: string, env: NodeJS.ProcessEnv, report: (command: Command, note: string) => void): Promise<void> {
  const file = join(folder, "syntax.yml");
  const escaped = commands.map(({ text }) => text.replaceAll("{{", '{{"{{"}}'));
  const tasks = Object.fromEntries(escaped.map((cmd, i) => [`c${i}`, { cmds: [{ cmd }] }]));
  writeFileSync(file, Bun.YAML.stringify({ version: "3", set: ["noexec"], silent: true, tasks: { all: { cmds: escaped.map((cmd) => ({ cmd })) }, ...tasks } }, null, 2));
  const read = (name: string): Promise<Output> => call(["task", "--taskfile", file, "--color=false", name], folder, env);
  if ((await read("all")).code === 0) return;
  for (const [i, { code, text }] of (await inParallel(commands.map((_, i) => i), (i) => read(`c${i}`))).entries()) if (code !== 0) report(commands[i], readError(text).note);
}
