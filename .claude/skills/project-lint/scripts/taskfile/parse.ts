import { posix } from "node:path";
import { getStaticYAMLValue, parseYAML, type AST } from "yaml-eslint-parser";
import { resolveFrom } from "../project/paths.ts";
import type { Project } from "../project/project.ts";

/** Čtení Taskfile a všech, které vkládá. */

export type Dict = Record<string, unknown>;
export const isDict = (value: unknown): value is Dict => typeof value === "object" && value !== null && !Array.isArray(value);
export const dict = (value: unknown): Dict => (isDict(value) ? value : {});
export const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : value === undefined || value === null ? [] : [value]);

/** Položky kořenové sekce. */
export const pairsOf = (ast: AST.YAMLProgram, section: string): AST.YAMLPair[] => {
  const rootPairs = (node: AST.YAMLNode | null | undefined): AST.YAMLPair[] => (node?.type === "YAMLMapping" ? node.pairs : []);
  return rootPairs(rootPairs(ast.body[0]?.content).find((pair) => keyOf(pair) === section)?.value);
};
export const keyOf = (pair: AST.YAMLPair): string => (pair.key?.type === "YAMLScalar" ? String(pair.key.value) : "");

interface Parsed {
  ast: AST.YAMLProgram;
  data: Dict;
}

const cache = new Map<string, Parsed | null>();

/** Rozebraný Taskfile. Null, když to není YAML. */
export function parseTaskfile(text: string): Parsed | null {
  const known = cache.get(text);
  if (known !== undefined) return known;
  let parsed: Parsed | null = null;
  try {
    const ast = parseYAML(text);
    parsed = { ast, data: dict(getStaticYAMLValue(ast)) };
  } catch {
    // Chybu v zápisu hlásí ESLint sám.
  }
  cache.set(text, parsed);
  return parsed;
}

export const parseYaml = (text: string | null): Dict | null => (text === null ? null : (parseTaskfile(text)?.data ?? null));

export const isRemote = (path: string): boolean => /^(?:https?|ssh|git):\/\/|^git@|\.git(?:\/\/|\?|$)/u.test(path);

export const includeTarget = (value: unknown): string => (typeof value === "string" ? value : String(dict(value).taskfile ?? ""));

/** Kde Taskfile leží, pod jakým jménem jsou jeho úlohy a ve které složce běží. */
export interface TaskfileUse {
  file: string;
  prefix: string;
  /** Od kořene projektu. Null, když je v ní šablona. */
  dir: string | null;
}

/** Hlavní Taskfile se vším, co vkládá. */
export interface Tasks {
  files: TaskfileUse[];
  /** Celé názvy úloh i s aliasy, interní a zástupné. */
  names: ReadonlySet<string>;
  /** Jmenné prostory i s dvojtečkou na konci. */
  spaces: ReadonlySet<string>;
  /** Jmenné prostory, jejichž soubor nejde přečíst. O úlohách v nich nic nevíme. */
  unknown: ReadonlySet<string>;
}

/** Cesta k místnímu souboru z `includes`. Null, když je vzdálená nebo je v ní šablona. */
export function includePath(target: string, from: string): string | null {
  if (target === "" || /\{\{|[$~]/u.test(target) || isRemote(target)) return null;
  const path = resolveFrom(from, target);
  return /\.ya?ml$/u.test(path) ? path : posix.join(path, "Taskfile.yml");
}

/** Projde Taskfile.yml a všechny vložené. `read` vrátí null, když soubor není. */
export function loadTasks(read: (path: string) => string | null): Tasks {
  const files: TaskfileUse[] = [];
  const names = new Set<string>();
  const spaces = new Set<string>();
  const unknown = new Set<string>();
  const visit = (use: TaskfileUse, parents: string[]): boolean => {
    const data = parents.includes(use.file) ? null : parseYaml(read(use.file));
    if (!data) return false;
    files.push(use);
    for (const [name, value] of Object.entries(dict(data.tasks))) {
      for (const each of [name, ...list(dict(value).aliases).map(String)]) names.add(use.prefix + each);
      if (name === "default" && use.prefix !== "") names.add(use.prefix.slice(0, -1));
    }
    for (const [space, value] of Object.entries(dict(data.includes))) {
      const { dir, flatten, aliases } = dict(value);
      const folder = typeof dir !== "string" ? use.dir : use.dir === null || dir.includes("{{") ? null : resolveFrom(use.file, dir);
      const path = includePath(includeTarget(value), use.file);
      for (const each of flatten === true ? [""] : [space, ...list(aliases).map(String)]) {
        const prefix = each === "" ? use.prefix : `${use.prefix}${each}:`;
        if (each !== "") spaces.add(prefix);
        if (path === null || !visit({ file: path, prefix, dir: folder }, [...parents, use.file])) unknown.add(prefix);
      }
    }
    return true;
  };
  visit({ file: "Taskfile.yml", prefix: "", dir: "." }, []);
  return { files, names, spaces, unknown };
}

const known = new WeakMap<Project, Tasks>();

/** Úlohy projektu. Přečtou se při prvním dotazu. */
export function tasksOf(project: Project): Tasks {
  const tasks = known.get(project) ?? loadTasks((path) => (project.files.has(path) ? project.read(path) : null));
  known.set(project, tasks);
  return tasks;
}
