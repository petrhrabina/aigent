import type { Project } from "../project/project.ts";
import { dict, isDict, keyOf, list, pairsOf, parseTaskfile, parseYaml, tasksOf, type Dict, type Tasks, type TaskfileUse } from "./parse.ts";

/** Jak úlohy drží pohromadě: kdo koho volá, kruhy a co nikdo nepoužívá nebo nenastavuje. Nic tu nehlásí nálezy. */

export const wildcard = (name: string): RegExp => new RegExp(`^${name.split("*").map((part) => part.replace(/[.+?^$()|[\]\\{}]/gu, "\\$&")).join(".+")}$`, "u");

/** Je úloha v projektu? Hvězdička může být v názvu úlohy (`build:*`) i v textu (`docker:*`). */
export function hasTask(tasks: Tasks, name: string): boolean {
  if (tasks.names.has(name) || [...tasks.unknown].some((prefix) => name.startsWith(prefix))) return true;
  return [...tasks.names].some((own) => (own.includes("*") && wildcard(own).test(name)) || (name.includes("*") && wildcard(name).test(own)));
}

export const inNamespace = (tasks: Tasks, name: string): boolean => [...tasks.spaces].some((prefix) => name.startsWith(prefix));

/** Proměnné, které aspoň jeden Taskfile čte. Null, když to nejde poznat: šablona čte všechny naráz. */
export function readVars(files: unknown[]): Set<string> | null {
  const reads = new Set<string>();
  let all = false;
  // `self` je proměnná, jejíž hodnota se prochází. `X: '{{.X | default 1}}'` ji nečte, jen předává.
  const visit = (value: unknown, self: string | null): void => {
    if (typeof value === "string") {
      for (const [, name] of value.matchAll(/(?<![\w)\]])\.([A-Za-z_]\w*)/gu)) if (name !== self) reads.add(name);
      for (const [body] of value.matchAll(/\{\{[\s\S]*?\}\}/gu)) for (const [, name] of body.matchAll(/"([A-Za-z_]\w*)"/gu)) reads.add(name);
      // Samotná tečka jsou všechny proměnné, uvnitř `range` a `with` jen jedna položka.
      const bare = /\{\{(?:(?!\}\})[\s\S])*[\s(]\.(?=[\s)|}])/u.test(value);
      if (bare && (!/\{\{-?\s*(?:range|with)\b/u.test(value) || /\{\{-?\s*(?:range|with)\b(?:(?!\}\})[\s\S])*\s\.\s*-?\}\}/u.test(value))) all = true;
    } else if (Array.isArray(value)) for (const item of value) visit(item, self);
    else {
      for (const [key, item] of Object.entries(dict(value))) {
        if (key === "for" && typeof dict(item).var === "string") reads.add(String(dict(item).var));
        if (key !== "vars") visit(item, self);
        else if (Array.isArray(item)) {
          for (const name of item) reads.add(String(dict(name).name ?? name));
          visit(item.filter(isDict), self);
        } else for (const [name, own] of Object.entries(dict(item))) visit(own, name);
      }
    }
  };
  for (const file of files) visit(file, null);
  return all ? null : reads;
}

export interface Entry {
  name: string;
  /** Název přímo v souboru, bez jmenného prostoru. */
  local: string;
  use: TaskfileUse;
  /** Řádek názvu úlohy, počítaný od 0. */
  row: number;
  full: Dict;
}

export const items = (full: Dict): Dict[] => [...list(full.cmds), ...list(full.cmd)].map((item) => (typeof item === "string" ? { cmd: item } : dict(item)));

export function readEntries(project: Project): Entry[] {
  const seen = new Set<string>();
  return tasksOf(project).files.flatMap((use) => {
    const parsed = parseTaskfile(project.read(use.file));
    return (parsed ? pairsOf(parsed.ast, "tasks") : []).flatMap((pair) => {
      const local = keyOf(pair);
      const value = dict(parsed?.data.tasks)[local];
      const entry = { name: use.prefix + local, local, use, row: pair.loc.start.line - 1, full: isDict(value) ? value : { cmds: list(value) } };
      if (seen.has(entry.name)) return [];
      seen.add(entry.name);
      return [entry];
    });
  });
}

/** Úloha podle jména z příkazové řádky nebo z výpisu Task. */
export function findEntry(entries: Entry[], name: string): Entry | undefined {
  return entries.find((entry) => entry.name === name)
    ?? entries.find(({ use, full }) => list(full.aliases).some((alias) => use.prefix + String(alias) === name))
    ?? entries.find((entry) => entry.name === `${name}:default`)
    ?? entries.find((entry) => entry.name.includes("*") && wildcard(entry.name).test(name));
}

interface Edge {
  /** Celé jméno volané úlohy. Šablona v něm je `*`. */
  name: string;
  /** Proběhne volání vždy? */
  always: boolean;
}

export function edges({ use, full }: Entry): Edge[] {
  const call = (value: unknown, always: boolean): Edge[] => {
    const name = typeof value === "string" ? value : dict(value).task;
    if (typeof name !== "string") return [];
    const target = name.replace(/\{\{[\s\S]*?\}\}/gu, "*");
    return [{ name: target.startsWith(":") ? target.slice(1) : use.prefix + target, always: always && dict(value).for === undefined && dict(value).if === undefined }];
  };
  return [...list(full.deps).flatMap((dep) => call(dep, true)), ...items(full).flatMap((item) => [...call("task" in item ? item : {}, true), ...call(dict(item.defer), true)])];
}

export const matches = (entry: Entry, name: string, entries: Entry[]): boolean => (name.includes("*") ? wildcard(name).test(entry.name) : findEntry(entries, name) === entry);

/** Co v projektu nikdo nepoužívá. I to, co používá jen něco nepoužitého. */
export interface Unused {
  entries: Entry[];
  vars: (name: string) => boolean;
}

/** O vloženém souboru, který nejde přečíst, nic nevíme. Potom se za nepoužité neoznačí nic. */
export function findUnused(project: Project): Unused {
  const known = unusedIn.get(project) ?? readUnused(project);
  unusedIn.set(project, known);
  return known;
}

const unusedIn = new WeakMap<Project, Unused>();

function readUnused(project: Project): Unused {
  if (tasksOf(project).unknown.size > 0) return { entries: [], vars: () => false };
  const all = readEntries(project);
  let alive = all;
  for (let size = -1; size !== alive.length; ) {
    size = alive.length;
    const called = [...new Set(alive.flatMap((entry) => edges(entry).map(({ name }) => name)))];
    const isIdle = (entry: Entry): boolean => entry.full.internal === true && !called.some((name) => matches(entry, name, all));
    // Soubor vložený víckrát má úlohu nepoužitou, jen když ji nevolá nikdo pod žádným jménem.
    alive = alive.filter((entry) => all.some((other) => other.use.file === entry.use.file && other.local === entry.local && alive.includes(other) && !isIdle(other)));
  }
  const entries = all.filter((entry) => !alive.includes(entry));
  const isDead = (file: string, name: string): boolean => entries.some((entry) => entry.use.file === file && entry.local === name);
  const files = [...new Set(tasksOf(project).files.map(({ file }) => file))].map((file) => {
    const data = parseYaml(project.read(file)) ?? {};
    return { ...data, tasks: Object.fromEntries(Object.entries(dict(data.tasks)).filter(([name]) => !isDead(file, name))) };
  });
  const gone = new Set<string>();
  const without = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(without);
    if (!isDict(value)) return value;
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, key === "vars" && isDict(item) ? Object.fromEntries(Object.entries(item).filter(([name]) => !gone.has(name)).map(([name, own]) => [name, without(own)])) : without(item)]));
  };
  const names = new Set<string>();
  const collect = (value: unknown): void => {
    for (const item of Array.isArray(value) ? value : []) collect(item);
    for (const [key, item] of Object.entries(dict(value))) {
      if (key === "vars") for (const name of Object.keys(dict(item))) names.add(name);
      collect(item);
    }
  };
  collect(files);
  for (let size = -1; size !== gone.size; ) {
    size = gone.size;
    const reads = readVars(files.map(without));
    if (reads) for (const name of names) if (!reads.has(name)) gone.add(name);
  }
  return { entries, vars: (name) => gone.has(name) };
}

/** Úlohy, které se volají dokola. */
export function findCycles(entries: Entry[]): string[][] {
  const canSkip = ({ full }: Entry): boolean => ["if", "status", "sources", "preconditions"].some((key) => full[key] !== undefined);
  const cycles: string[][] = [];
  const done = new Set<Entry>();
  const visit = (entry: Entry, path: Entry[]): void => {
    const at = path.indexOf(entry);
    if (at >= 0) return void cycles.push([...path.slice(at), entry].map(({ name }) => name));
    if (done.has(entry) || canSkip(entry)) return;
    for (const edge of edges(entry)) {
      const target = edge.always && !edge.name.includes("*") ? findEntry(entries, edge.name) : undefined;
      if (target && !target.name.includes("*")) visit(target, [...path, entry]);
    }
    done.add(entry);
  };
  for (const entry of entries) visit(entry, []);
  return cycles;
}

const SPECIAL = new Set(
  "CLI_ARGS CLI_ARGS_LIST CLI_FORCE CLI_SILENT CLI_VERBOSE CLI_OFFLINE CLI_ASSUME_YES TASK ALIAS TASK_EXE TASK_DIR TASK_VERSION ROOT_TASKFILE ROOT_DIR TASKFILE TASKFILE_DIR USER_WORKING_DIR CHECKSUM TIMESTAMP ITEM KEY EXIT_CODE MATCH".split(" "),
);

/** Proměnné, které nenastavuje nic ve všech Taskfile. Stačí jediná zmínka o nastavení, třeba `X=` v popisu. */
export function findUndefined(project: Project): { file: string; row: number; name: string }[] {
  const defined = new Set([...SPECIAL, ...Object.keys(process.env)]);
  const collect = (value: unknown): void => {
    for (const item of Array.isArray(value) ? value : []) collect(item);
    for (const [key, item] of Object.entries(dict(value))) {
      if (key === "vars" || key === "env") for (const name of Array.isArray(item) ? item : Object.keys(dict(item))) defined.add(String(dict(name).name ?? name));
      if (key === "as") defined.add(String(item));
      collect(item);
    }
  };
  const files = tasksOf(project).files.map(({ file }) => ({ file, text: project.read(file) }));
  for (const { text } of files) {
    collect(parseYaml(text));
    for (const [, name] of text.matchAll(/(?<![\w.])([A-Z][A-Z0-9_]*)=/gu)) defined.add(name);
  }
  return files.flatMap(({ file, text }) =>
    text.split("\n").flatMap((line, row) => {
      if (/^\s*#/u.test(line)) return [];
      return [...line.matchAll(/\{\{([\s\S]*?)\}\}/gu)].flatMap(([, body]) => {
        // Podmínka a `default` s nenastavenou proměnnou počítají.
        if (/\b(?:default|if|with|coalesce|empty|hasKey)\b/u.test(body)) return [];
        return [...body.replace(/"[^"]*"/gu, "").matchAll(/(?<![\w.)\]])\.([A-Z][A-Z0-9_]*)/gu)].flatMap(([, name]) => (defined.has(name) ? [] : [{ file, row, name }]));
      });
    }),
  );
}
