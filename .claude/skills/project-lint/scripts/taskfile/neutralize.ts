import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import type { Project } from "../project/project.ts";
import { items } from "./graph.ts";
import { dict, isDict, list, tasksOf, type Dict, type TaskfileUse } from "./parse.ts";

/** Náhradní hodnota místo té, kterou by zjistil až příkaz. */
export const PLACEHOLDER = "1";
/** První řádek příkazu, který v úloze není mezi `cmds`, nebo má podmínku. Kontroluje se jen jeho zápis. */
export const PROBE = "# project-lint";

/** Úloha v kopii, která nese příkazy globálních proměnných. */
export const GLOBALS = "project-lint-globals";

/** Kopie Taskfile, ve které není nic, co by `--dry` spustil. Do `fake` přidá proměnné s náhradní hodnotou. */
export function neutralize(data: Dict, use: TaskfileUse, root: string, project: Project, fake: Set<string>): Dict {
  const freeze = (vars: unknown, probes: string[]): Dict =>
    Object.fromEntries(Object.entries(dict(vars)).map(([name, value]) => {
      const sh = dict(value).sh;
      if (typeof sh !== "string") return [name, value];
      probes.push(sh);
      fake.add(name);
      return [name, PLACEHOLDER];
    }));
  const probe = (text: string): Dict => ({ cmd: `${PROBE}\n${text}` });

  const task = (value: unknown): Dict => {
    const probes: string[] = [];
    const { status, preconditions, prompt: _p, if: condition, label: _l, silent: _s, watch: _w, timeout: _t, cmd: _c, interactive: _i, dir, ...rest } = isDict(value) ? value : { cmds: list(value) };
    const call = (entry: Dict): Dict => {
      const { if: when, silent: _silent, timeout: _timeout, ...kept } = entry;
      if (typeof when === "string") probes.push(when);
      if (typeof when === "string" && typeof kept.cmd === "string") kept.cmd = probe(kept.cmd).cmd;
      if (kept.vars !== undefined) kept.vars = freeze(kept.vars, probes);
      if (isDict(kept.defer)) kept.defer = call(kept.defer);
      return kept;
    };
    const deps = list(rest.deps).map((dep) => (isDict(dep) ? call(dep) : dep));
    const cmds = items({ cmds: rest.cmds, cmd: isDict(value) ? value.cmd : undefined }).map(call);
    for (const text of [...list(status), ...list(preconditions).map((item) => dict(item).sh ?? item), condition]) if (typeof text === "string") probes.push(text);
    const keepDir = typeof dir === "string" && !dir.includes("{{") && use.dir !== null && existsSync(resolve(root, use.dir, dir));
    if (typeof dir === "string" && !keepDir) probes.push(`cd "${dir}"`);
    const vars = freeze(rest.vars, probes);
    const env = freeze(rest.env, probes);
    return { ...rest, ...(keepDir ? { dir } : {}), vars, env, deps, cmds: [...probes.map(probe), ...cmds] };
  };

  const probes: string[] = [];
  const { silent: _silent, output: _output, interval: _interval, ...rest } = data;
  const includes = Object.entries(dict(data.includes)).flatMap(([space, value]) => {
    // Soubor, který nejde přečíst, ohlásí `task-include`.
    if ([...tasksOf(project).unknown].some((prefix) => prefix === `${use.prefix}${space}:` || (dict(value).flatten === true && prefix === use.prefix))) return [];
    const include = typeof value === "string" ? { taskfile: value } : dict(value);
    const { dir, ...kept } = include;
    const path = typeof dir === "string" && !dir.includes("{{") ? resolve(root, dirname(use.file), dir) : null;
    return [[space, { ...kept, ...(path && existsSync(path) ? { dir: path } : {}), ...(include.vars === undefined ? {} : { vars: freeze(include.vars, probes) }) }]];
  });
  const vars = freeze(data.vars, probes);
  const env = freeze(data.env, probes);
  const tasks = Object.fromEntries(Object.entries(dict(data.tasks)).map(([name, value]) => [name, task(value)]));
  if (probes.length) tasks[GLOBALS] = { cmds: probes.map(probe) };
  return { ...rest, includes: Object.fromEntries(includes), vars, env, tasks };
}
