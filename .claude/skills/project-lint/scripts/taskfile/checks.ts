import { posix } from "node:path";
import type { Rule, SourceCode } from "eslint";
import { getStaticYAMLValue, type AST } from "yaml-eslint-parser";
import type { Project } from "../project/project.ts";
import { findUnused, hasTask, wildcard } from "./graph.ts";
import { dict, includePath, includeTarget, isDict, isRemote, keyOf, list, pairsOf, tasksOf, type Dict, type TaskfileUse } from "./parse.ts";

/** Pravidla pro Taskfile, na která hotový plugin není. */

interface Call {
  name: string;
  vars: Dict;
}

interface Task {
  name: string;
  pair: AST.YAMLPair;
  full: Dict;
  cmds: string[];
  deps: Call[];
  calls: Call[];
}

interface File {
  path: string;
  use: TaskfileUse;
  code: SourceCode;
  ast: AST.YAMLProgram;
  root: Dict;
  tasks: Task[];
  /** Úloha z tohoto souboru, „unknown“ pro existující odjinud a null, když není nikde. */
  find(name: string): Task | "unknown" | null;
}

type Report = (where: AST.YAMLNode | AST.Comment | number, note: string, fix?: () => { range: [number, number]; text: string } | null) => void;
type Check = (file: File, report: Report, project: Project) => void;

function readCall(value: unknown): Call | null {
  if (typeof value === "string") return { name: value, vars: {} };
  const entry = dict(value);
  return typeof entry.task === "string" ? { name: entry.task, vars: dict(entry.vars) } : null;
}

function readTask(pair: AST.YAMLPair): Task {
  const value = pair.value ? getStaticYAMLValue(pair.value) : null;
  const full: Dict = isDict(value) ? value : { cmds: list(value) };
  const entries = [...list(full.cmds), ...list(full.cmd)];
  const targets = entries.flatMap((item) => [dict(item), dict(dict(item).defer)]);
  return {
    name: keyOf(pair),
    pair,
    full,
    cmds: entries.flatMap((item) => [item, dict(item).cmd, dict(item).defer, dict(dict(item).defer).cmd]).filter((text) => typeof text === "string"),
    calls: targets.flatMap((target) => ("task" in target ? (readCall(target) ?? []) : [])),
    deps: list(full.deps).flatMap((dep) => readCall(dep) ?? []),
  };
}

function readFile(code: SourceCode, path: string, project: Project): File {
  const ast = code.ast as unknown as AST.YAMLProgram;
  const use = tasksOf(project).files.find((entry) => entry.file === path) ?? { file: path, prefix: "", dir: "." };
  const tasks = pairsOf(ast, "tasks").map(readTask);
  const find = (name: string): Task | "unknown" | null => {
    if (name.includes("{{")) return "unknown";
    const plain = name.replace(/^:/u, "");
    if (plain === name || path === "Taskfile.yml") {
      const own = tasks.find((task) => task.name === plain || list(task.full.aliases).includes(plain)) ?? tasks.find((task) => task.name.includes("*") && wildcard(task.name).test(plain));
      if (own) return own;
    }
    return hasTask(tasksOf(project), plain === name ? use.prefix + plain : plain) ? "unknown" : null;
  };
  return { path, use, code, ast, root: dict(getStaticYAMLValue(ast)), tasks, find };
}

/** Kde v úloze text začíná. */
function locate({ code }: File, { pair }: Task, text: string): number {
  const first = text.split("\n").find((part) => part.trim() !== "")?.trim() ?? "";
  const index = code.text.indexOf(first, pair.range[0]);
  return first === "" || index < 0 || index >= pair.range[1] ? pair.range[0] : index;
}

/** Konec uzlu bez konců řádků, které k němu počítá parser. */
const endOf = ({ code }: File, node: AST.YAMLNode): number => node.range[0] + code.text.slice(...node.range).trimEnd().length;
const textOf = (file: File, node: AST.YAMLNode): string => file.code.text.slice(node.range[0], endOf(file, node));
const hasComment = ({ ast }: File, from: number, to: number): boolean => ast.comments.some(({ range }) => range[0] >= from && range[1] <= to);

/** Smaže položku mapy. Poslední zbylou i s jejím rodičem, protože prázdný klíč Task nepřečte. */
function removal(file: File, pair: AST.YAMLPair): { range: [number, number]; text: string } {
  const { pairs, parent } = pair.parent;
  const at = pairs.indexOf(pair);
  if (pairs.length === 1 && parent?.type === "YAMLPair") return removal(file, parent);
  const range: [number, number] = at < pairs.length - 1 ? [pair.range[0], pairs[at + 1]?.range[0] ?? 0] : [endOf(file, pairs[at - 1] ?? pair), endOf(file, pair)];
  return { range, text: "" };
}

const START = String.raw`(?:^|[;&|({\n]|\bthen\b|\bdo\b)[ \t]*`;
const at = (source: string): RegExp => new RegExp(START + source, "u");

const HARD: [RegExp, string][] = [
  [at(String.raw`cd\s+[^\s-]`), "`cd` → `dir:`"],
  [at(String.raw`(?:source|\.)\s+\S*\.env\b`), "načtení `.env` → `dotenv:`"],
  [at(String.raw`(?:task|\$\{?TASK_EXE\}?|\{\{\.TASK_EXE\}\})\s+(?!-)[\w:]`), "volání úlohy → `- task: název`"],
  [at(String.raw`set\s+-[a-z]*[eux]`), "`set -e` → `set: [errexit, nounset, pipefail]` na začátku souboru"],
  [at(String.raw`read\s+(?:-\w+\s+)*-\w*p`), "`read -p` → `prompt:`"],
  [at(String.raw`trap\s`), "`trap` → `- defer:` hned za přípravou"],
  [at(String.raw`for\s+\w+\s+in\b[\s\S]*?\bdo\b`), "`for … do` → `for:`"],
  [/(?<![&>])&(?![&>\d])[\s\S]*\bwait\b/u, "`&` a `wait` → `deps:`"],
  [/\|\|\s*(?:true|:)(?=\s|$|;)/u, "`|| true` → `ignore_error: true`"],
  [/\bcommand\s+-v\s[^|&;]*\|\|/u, "`command -v` → `preconditions:` s `msg`"],
  [/(?:\$\(|`)\s*uname\b/u, "`uname` → `platforms:` nebo `{{OS}}`"],
  [/\[\[?\s+-z\s[\s\S]*?\bexit\b/u, "`[ -z … ] && exit` → `requires: { vars: […] }`"],
];

const SOFT: [RegExp, string][] = [
  [at(String.raw`export\s+\w`), "`export` → `env:`"],
  [at(String.raw`if\s`), "`if` → `if:`, `status:` nebo `preconditions:`"],
  [at(String.raw`\[\[?\s+-[fde]\s`), "`[ -f … ]` → `status:` nebo `sources:` a `generates:`"],
  [at(String.raw`case\s[\s\S]*?\bin\b`), "`case` → `requires` s `enum`"],
  [at(String.raw`while\s`), "`while` → `watch: true` nebo skript"],
  [at(String.raw`timeout\s+\d`), "`timeout` → `timeout:`"],
  [/\bxargs\b[^\n]*\s-P/u, "`xargs -P` → `deps:` s `for:`"],
  [/\|\|\s*(?:exit\b|\{[^}]*\bexit\b)/u, "`|| exit` → `preconditions:`"],
  [/\$\{\w+:-/u, "`${X:-výchozí}` → globální `vars`, nebo `default`"],
  [/"\$@"/u, '`"$@"` → `{{.CLI_ARGS}}`'],
  [/\bjq\s+(?:-\w+\s+)*['"]?\.[\w.]+['"]?\s+\S+\.json\b/u, "`jq` → `ref: fromJson .X`"],
];

/** Skript spuštěný příkazem: `bun tools/a.ts`, `sh a.sh`, `./a.sh`. */
const SCRIPT = /(?:^|[;&|(\n])\s*(?:\w+=\S*\s+)*(?:(?:bun|node|sh|bash|zsh)\s+(?:run\s+)?|(?=\.{1,2}\/))((?:[\w.@-]+\/)*[\w.@-]+\.(?:tsx?|[mc]?js|sh))(?=[\s;)]|$)/gu;
const usesVar = (text: string, name: string): boolean => new RegExp(`\\.${name}(?!\\w)`, "u").test(text);
const isConstant = (value: unknown): boolean => (typeof value === "string" && !value.includes("{{")) || typeof value === "number" || typeof value === "boolean" || Array.isArray(value);

const NOT_A_COMMAND = /^(?:if|then|else|elif|fi|for|do|done|while|until|case|esac|exit|true|false|echo|printf|set|cd|export|wait|trap|return|task|\[\[?|[{}()!;])$/u;

/** Prvních 3 části každého příkazu, bez proměnných před ním. */
export function commandKeys(cmd: string): string[] {
  const text = cmd.replace(/^\s*#.*$/gmu, "").replace(/\\\n/gu, " ").replace(/\{\{[\s\S]*?\}\}/gu, (all) => all.replace(/\s+/gu, ""));
  const parts = text.match(/(?:"(?:\\.|[^"\\])*"|'[^']*'|(?<!&)&(?!&)|(?<!\|)\|(?!\|)|[^"'&|;\n])+/gu) ?? [];
  return parts.flatMap((part) => {
    const words = (part.match(/(?:"(?:\\.|[^"\\])*"|'[^']*'|[^\s"'])+/gu) ?? []).slice();
    while (words.length && /^[A-Za-z_]\w*=/u.test(words[0])) words.shift();
    return words.length === 0 || NOT_A_COMMAND.test(words[0]) ? [] : [words.slice(0, 3).join(" ")];
  });
}

/** Úlohy, na kterých v 1 běhu závisí víc různých úloh, a přitom nemají `run: once`. */
function sharedSetup(from: Task, find: File["find"]): Task[] {
  const users = new Map<Task, Set<Task>>();
  const seen = new Set<Task>();
  const visit = (task: Task): void => {
    if (seen.has(task)) return;
    seen.add(task);
    for (const [call, isDep] of [...task.deps.map((dep) => [dep, true] as const), ...task.calls.map((dep) => [dep, false] as const)]) {
      const target = find(call.name);
      if (target === null || target === "unknown") continue;
      if (isDep && Object.keys(call.vars).length === 0) users.set(target, (users.get(target) ?? new Set()).add(task));
      visit(target);
    }
  };
  visit(from);
  return [...users].filter(([task, by]) => by.size > 1 && (task.full.run === undefined || task.full.run === "always")).map(([task]) => task);
}

function areTwins(a: Task, b: Task): boolean {
  const left = a.name.split(/[:-]/u);
  const right = b.name.split(/[:-]/u);
  const differs = left.flatMap((part, i) => (part === right[i] ? [] : [i]));
  if (left.length !== right.length || differs.length !== 1) return false;
  const body = (task: Task, word: string): string => {
    const { desc: _d, summary: _s, aliases: _a, ...rest } = task.full;
    // U jednořádkové úlohy by společná úloha nic nezjednodušila.
    if (Object.keys(rest).filter((key) => key !== "deps").length < 2 && task.cmds.length + task.calls.length < 2) return "";
    const text = JSON.stringify(rest);
    const masked = text.replace(new RegExp(`(?<![\\p{L}\\p{N}])${word.replace(/[^\w]/gu, "\\$&")}(?![\\p{L}\\p{N}])`, "gu"), "\u0000");
    return masked === text ? "" : masked;
  };
  const one = body(a, left[differs[0]]);
  return one !== "" && one === body(b, right[differs[0]]);
}


const SUBSTITUTION = /\$\((?!\()[^()]+\)/gu;
/** Příkaz bez komentářů a jeho shell. Šablona není shell, `{{if …}}` je v pořádku. */
const commandsOf = (task: Task): { raw: string; cmd: string; shell: string }[] =>
  task.cmds.map((raw) => {
    const cmd = raw.replace(/^\s*#.*$/gmu, "").trim();
    return { raw, cmd, shell: cmd.replace(/\{\{(?!\.TASK_EXE\}\})[\s\S]*?\}\}/gu, "X") };
  });

const shellCheck = (patterns: [RegExp, string][]): Check => (file, report) => {
  for (const task of file.tasks) for (const { raw, shell } of commandsOf(task)) for (const [pattern, note] of patterns) if (pattern.test(shell)) report(locate(file, task, raw), `${task.name}: ${note}`);
};

/** Každé volání jiné úlohy i s tím, koho volá. */
const callsOf = (file: File): { task: Task; call: Call; target: Task | "unknown" | null; where: number }[] =>
  file.tasks.flatMap((task) => [...task.deps, ...task.calls].map((call) => ({ task, call, target: file.find(call.name), where: locate(file, task, call.name) })));

const CHECKS: Record<string, Check> = {
  "task-comment": ({ ast, code }, report) => {
    for (const comment of ast.comments) {
      if (comment.loc.start.line === 1 && /^\s*yaml-language-server:/u.test(comment.value)) continue;
      report(comment, comment.value.replace(/^#*\s*/u, "").slice(0, 60), () => {
        const before = code.text.slice(0, comment.range[0]);
        const lineStart = before.lastIndexOf("\n") + 1;
        // Komentář na vlastním řádku zmizí i s ním.
        const alone = before.slice(lineStart).trim() === "";
        return { range: [alone ? lineStart : before.trimEnd().length, comment.range[1] + (alone && code.text[comment.range[1]] === "\n" ? 1 : 0)], text: "" };
      });
    }
  },
  "task-default": ({ tasks: [first] }, report) => {
    if (first?.name !== "default") report(first?.pair ?? 0, first ? `první je ${first.name}` : "žádná úloha");
  },
  "task-order": (file, report) => {
    const { tasks } = file;
    const firstInternal = tasks.find(({ full }) => full.internal === true);
    for (const task of firstInternal ? tasks.slice(tasks.indexOf(firstInternal)) : []) {
      if (task.full.internal === true) continue;
      report(task.pair, `${task.name} je za ${firstInternal?.name}`, () => {
        const [first, last] = [tasks[0], tasks[tasks.length - 1]];
        if (!first || !last) return null;
        const range: [number, number] = [first.pair.range[0], endOf(file, last.pair)];
        // Nejdřív musí zmizet komentáře, jinak by se ztratily bez ohlášení.
        if (hasComment(file, ...range)) return null;
        const sorted = [...tasks.filter(({ full }) => full.internal !== true), ...tasks.filter(({ full }) => full.internal === true)];
        return { range, text: sorted.map(({ pair }) => textOf(file, pair)).join(`\n\n${" ".repeat(first.pair.loc.start.column)}`) };
      });
    }
  },
  "task-gap": (file, report) => {
    const sections = file.ast.body[0]?.content;
    const settings = (pair: AST.YAMLPair): boolean => !["version", "includes", "vars", "env", "dotenv", "tasks"].includes(keyOf(pair));
    for (const pairs of [sections?.type === "YAMLMapping" ? sections.pairs : [], file.tasks.map(({ pair }) => pair)]) {
      pairs.slice(1).forEach((pair, i) => {
        const previous = pairs[i];
        // Nastavení pod sebou, třeba `silent` a `run`, mezeru mezi sebou mít nemusí.
        if (!previous || (pairs[0]?.loc.start.column === 0 && settings(pair) && settings(previous))) return;
        const end = endOf(file, previous);
        if (!/\n[ \t]*\n/u.test(file.code.text.slice(end, pair.range[0]))) report(pair, `nad \`${keyOf(pair)}\` chybí prázdný řádek`, () => ({ range: [end, end], text: "\n" }));
      });
    }
    // Prázdný řádek uvnitř úlohy zbývá po seřazení klíčů.
    for (const { name, pair } of file.tasks) {
      const keys = pair.value?.type === "YAMLMapping" ? pair.value.pairs : [];
      keys.slice(1).forEach((key, i) => {
        const end = endOf(file, keys[i] ?? key);
        const gap = /^\n(?:[ \t]*\n)+/u.exec(file.code.text.slice(end, key.range[0]))?.[0];
        if (gap) report(key, `${name}: prázdný řádek nad \`${keyOf(key)}\``, () => ({ range: [end, end + gap.length], text: "\n" }));
      });
    }
  },
  "task-template": ({ code, ast }, report) => {
    for (const match of code.text.matchAll(/\{\{[ \t]+(?=[^\s-])|(?<=[^\s-])[ \t]+\}\}/gu)) {
      const [from, to] = [match.index, match.index + match[0].length];
      if (!ast.comments.some(({ range }) => range[0] <= from && range[1] >= to)) report(from, "mezera v šabloně", () => ({ range: [from, to], text: match[0].trim() }));
    }
  },
  "task-cmd": (file, report) => {
    for (const { name, pair, full } of file.tasks) {
      const cmds = pair.value?.type === "YAMLMapping" ? pair.value.pairs.find((item) => keyOf(item) === "cmds") : undefined;
      if (!cmds || !Array.isArray(full.cmds) || full.cmds.length > 1) continue;
      report(cmds, `${name}: ${full.cmds.length}`, () => {
        const entry = cmds.value?.type === "YAMLSequence" ? cmds.value.entries[0] : null;
        if (!entry || hasComment(file, ...cmds.range)) return null;
        const indent = cmds.loc.start.column + 2;
        const isBlock = entry.type === "YAMLMapping" && entry.style === "block";
        const text = isBlock ? textOf(file, entry).replaceAll(`\n${" ".repeat(entry.loc.start.column)}`, `\n${" ".repeat(indent)}`) : textOf(file, entry);
        return { range: [cmds.range[0], endOf(file, cmds)], text: `cmd:${isBlock ? `\n${" ".repeat(indent)}` : " "}${text}` };
      });
    }
  },
  "task-unused": (file, report, project) => {
    const { entries } = findUnused(project);
    for (const { name, pair } of file.tasks) if (entries.some((entry) => entry.use.file === file.path && entry.local === name)) report(pair, name, () => removal(file, pair));
  },
  "task-var-unused": (file, report, project) => {
    const unused = findUnused(project);
    const visit = (node: AST.YAMLNode | null | undefined): void => {
      if (node?.type === "YAMLWithMeta") return visit(node.value);
      if (node?.type === "YAMLSequence") for (const entry of node.entries) visit(entry);
      for (const pair of node?.type === "YAMLMapping" ? node.pairs : []) {
        for (const own of keyOf(pair) === "vars" && pair.value?.type === "YAMLMapping" ? pair.value.pairs : []) if (unused.vars(keyOf(own))) report(own, keyOf(own), () => removal(file, own));
        visit(pair.value);
      }
    };
    visit(file.ast.body[0]?.content);
  },
  "task-include": (file, report, project) => {
    for (const pair of pairsOf(file.ast, "includes")) {
      const value = pair.value ? getStaticYAMLValue(pair.value) : null;
      const target = includeTarget(value);
      if (isRemote(target) && !dict(value).checksum) report(pair, `${keyOf(pair)}: ${target} bez \`checksum\``);
      const path = includePath(target, file.path);
      if (path && !project.files.has(path) && dict(value).optional !== true) report(pair, `${keyOf(pair)}: ${target} neexistuje`);
    }
    if (file.path !== "Taskfile.yml") return;
    const used = new Set(tasksOf(project).files.map((entry) => entry.file));
    for (const path of project.files) if (/^taskfiles\/.+\.ya?ml$/u.test(path) && !used.has(path)) report(0, `${path} není v \`includes\``);
  },
  "task-ref": (file, report) => {
    for (const { task, call, target, where } of callsOf(file)) if (target === null) report(where, `${task.name} → ${call.name}`);
  },
  "task-list-ref": (file, report) => {
    for (const { task, call, where } of callsOf(file)) {
      for (const [key, value] of Object.entries(call.vars)) {
        const from = typeof value === "string" ? /^\s*\{\{\s*\.(\w+)\s*\}\}\s*$/u.exec(value)?.[1] : undefined;
        if (from && Array.isArray(dict(task.full.vars)[from] ?? dict(file.root.vars)[from])) report(where, `${task.name}: ${key}: '{{.${from}}}'`);
      }
    }
  },
  "task-var-shadow": (file, report) => {
    for (const { task, call, target } of callsOf(file)) {
      if (target === null || target === "unknown") continue;
      for (const key of Object.keys(call.vars)) if (isConstant(dict(target.full.vars)[key])) report(target.pair, `${target.name}: ${key}, předává ji ${task.name}`);
    }
    for (const task of file.tasks) {
      for (const [key, value] of Object.entries(dict(task.full.vars))) {
        if (isConstant(value) && new RegExp(`(?<![\\w.])${key}=`, "u").test(`${String(task.full.desc)}\n${String(task.full.summary)}`)) report(locate(file, task, `${key}:`), `${task.name}: ${key}, podle popisu jde zadat z příkazové řádky`);
      }
    }
  },
  "task-label": (file, report) => {
    const found = new Set<Task>();
    for (const { call, target } of callsOf(file)) {
      if (target === null || target === "unknown" || Object.keys(call.vars).length === 0) continue;
      if (target.full.sources !== undefined && target.full.label === undefined && !target.name.includes("*")) found.add(target);
    }
    for (const { name, pair } of found) report(pair, name);
  },
  "task-run-once": ({ tasks, root, find }, report) => {
    if (root.run !== undefined && root.run !== "always") return;
    for (const { name, pair } of new Set(tasks.flatMap((task) => sharedSetup(task, find)))) report(pair, name);
  },
  "task-shell": shellCheck(HARD),
  "task-shell-logic": (file, report, project) => {
    shellCheck(SOFT)(file, report, project);
    for (const { name, pair, cmds } of file.tasks) {
      const prefixes = cmds.flatMap((cmd) => /^([A-Z_][A-Z0-9_]*=\S+)\s+\S/u.exec(cmd.trim())?.[1] ?? []);
      for (const prefix of new Set(prefixes)) {
        const count = prefixes.filter((item) => item === prefix).length;
        if (count > 1) report(pair, `${name}: \`${prefix}\` ${count}× → \`env:\``);
      }
    }
  },
  "task-var-shell": (file, report) => {
    const globals = dict(file.root.vars);
    const globalEnv = dict(file.root.env);
    for (const task of file.tasks) {
      const { full, name } = task;
      const [vars, env] = [dict(full.vars), dict(full.env)];
      const required = list(dict(full.requires).vars).map((item) => String(dict(item).name ?? item));
      for (const { raw, cmd } of commandsOf(task)) {
        for (const key of full.dotenv === undefined && file.root.dotenv === undefined ? new Set([...Object.keys(globals), ...Object.keys(vars)]) : []) {
          if (key in env || key in globalEnv || new RegExp(`(?<![\\w.])${key}=`, "u").test(cmd)) continue;
          if (new RegExp(`\\$(?:${key}(?!\\w)|\\{${key}[}:])`, "u").test(cmd)) report(locate(file, task, raw), `${name}: \`$${key}\` je z \`vars\``);
        }
        for (const key of Object.keys(env)) {
          if (key in vars || key in globals || key in globalEnv || required.includes(key)) continue;
          if (new RegExp(`\\{\\{[^}]*\\.${key}(?!\\w)`, "u").test(cmd)) report(locate(file, task, raw), `${name}: \`{{.${key}}}\` je z \`env\` úlohy`);
        }
      }
    }
  },
  "task-dead-path": (file, report, project) => {
    for (const task of file.tasks) {
      const own = String(task.full.dir ?? ".");
      if (file.use.dir === null || own.includes("{{")) continue;
      for (const { raw, cmd } of commandsOf(task)) {
        for (const match of cmd.matchAll(SCRIPT)) {
          const path = posix.join(file.use.dir, own, match[1] ?? "");
          if (!path.startsWith("..") && !project.files.has(path) && !project.ignored(path)) report(locate(file, task, raw), `${task.name}: ${path}`);
        }
      }
    }
  },
  "task-repeat": (file, report) => {
    const uses = file.tasks.flatMap((task) => task.cmds.flatMap((cmd) => [...new Set(cmd.match(SUBSTITUTION) ?? [])].map((text) => ({ task, text }))));
    for (const text of new Set(uses.map((use) => use.text))) {
      const users = uses.filter((use) => use.text === text).map(({ task }) => task);
      const last = users.at(-1);
      if (last && users.length > 1) report(locate(file, last, text), `${text} ${users.length}× v ${[...new Set(users.map(({ name }) => name))].join(", ")}`);
    }
  },
  "task-duplicate": (file, report) => {
    const seen = new Map<string, { task: Task; cmd: string }[]>();
    for (const task of file.tasks) for (const cmd of task.cmds) for (const key of commandKeys(cmd)) seen.set(key, [...(seen.get(key) ?? []), { task, cmd }]);
    for (const [key, uses] of seen) {
      const second = uses[1];
      if (second) report(locate(file, second.task, second.cmd), `\`${key}\` ${uses.length}× v ${[...new Set(uses.map(({ task }) => task.name))].join(", ")}`);
    }
  },
  "task-twins": ({ tasks }, report) => {
    const twins = new Set<Task>();
    for (const task of tasks) {
      const other = tasks.find((item) => item !== task && !twins.has(item) && areTwins(task, item));
      if (!other) continue;
      twins.add(task);
      report(task.pair, `${task.name}, ${other.name}`);
    }
  },
  "task-global-sh": ({ path, root, tasks, ast }, report) => {
    if (tasks.length < 2 || path !== "Taskfile.yml") return;
    const globals = Object.entries(dict(root.vars));
    for (const pair of pairsOf(ast, "vars")) {
      if (typeof dict(dict(root.vars)[keyOf(pair)]).sh !== "string") continue;
      const names = [keyOf(pair)];
      for (const name of names) for (const [other, value] of globals) if (!names.includes(other) && usesVar(JSON.stringify(value), name)) names.push(other);
      const used = tasks.filter(({ full }) => names.some((name) => usesVar(JSON.stringify(full), name))).length;
      if (used * 2 < tasks.length) report(pair, `${keyOf(pair)}: používá ji ${used} z ${tasks.length} úloh`);
    }
  },
};

/** Pravidla nad jedním projektem. `pathOf` převede cestu z ESLintu na cestu od kořene. */
export const taskRules = (project: Project, pathOf: (filename: string) => string): Record<string, Rule.RuleModule> =>
  Object.fromEntries(
    Object.entries(CHECKS).map(([name, check]) => [
      name,
      {
        meta: { type: "problem", fixable: "code", schema: [] },
        create: ({ sourceCode, filename, report }) => ({
          Program() {
            const file = readFile(sourceCode, pathOf(filename), project);
            check(
              file,
              (where, message, fix) => {
                const loc = typeof where === "number" ? { start: sourceCode.getLocFromIndex(where), end: sourceCode.getLocFromIndex(where) } : where.loc;
                const made = fix?.();
                report({ loc, message, ...(made ? { fix: (fixer) => fixer.replaceTextRange(made.range, made.text) } : {}) });
              },
              project,
            );
          },
        }),
      } satisfies Rule.RuleModule,
    ]),
  );
