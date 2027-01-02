import { lintFile } from "./eslint.ts";
import { createProject, type Project } from "./project/project.ts";
import { commandsOf, snapshot, type Snapshot } from "./taskfile/dry-run.ts";
import { findUnused } from "./taskfile/graph.ts";
import { dict, isDict, parseYaml, tasksOf, type Dict } from "./taskfile/parse.ts";

/** Projekt s jiným obsahem některých souborů, než je na disku. */
export const withTexts = (project: Project, texts: ReadonlyMap<string, string>): Project =>
  createProject(project.files, (path) => texts.get(path) ?? project.read(path), (path) => project.ignored(path));

const tidy = (text: string): string => text.replace(/\{\{\s+(?=[^\s-])/gu, "{{").replace(/([^\s-])\s+\}\}/gu, "$1}}");
const sorted = (value: Dict): Dict => Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)));

/** Podoba, ve které jsou dva Taskfile stejné, když se liší jen tím, co oprava smí změnit. Pořadí `vars` se nemění, záleží na něm. */
function canonical(text: string, file: string, project: Project): string | null {
  const data = parseYaml(text);
  if (data === null) return null;
  const unused = findUnused(project);
  const isGone = (name: string): boolean => unused.entries.some((entry) => entry.use.file === file && entry.local === name);
  const trim = (value: unknown): unknown => {
    if (typeof value === "string") return tidy(value);
    if (Array.isArray(value)) return value.map(trim);
    if (!isDict(value)) return value;
    return Object.fromEntries(
      Object.entries(value).flatMap(([key, item]) => {
        if (key !== "vars" || !isDict(item)) return [[key, trim(item)]];
        const kept = Object.entries(item).filter(([name]) => !unused.vars(name));
        return kept.length > 0 ? [[key, trim(Object.fromEntries(kept))]] : [];
      }),
    );
  };
  const task = (value: unknown): unknown => {
    if (!isDict(value)) return value;
    const { cmds, ...rest } = value;
    return sorted(Array.isArray(cmds) && cmds.length === 1 ? { ...rest, cmd: cmds[0] } : value);
  };
  const tasks = Object.entries(dict(data.tasks)).flatMap(([name, value]) => (isGone(name) ? [] : [[name, task(trim(value))]]));
  return JSON.stringify(sorted({ ...dict(trim({ ...data, tasks: {} })), tasks: sorted(Object.fromEntries(tasks)) }));
}

/** První pojistka: opravený text je platný Taskfile se stejným obsahem. */
export const isSafe = (before: string, after: string, file: string, project: Project): boolean => {
  const expected = canonical(before, file, project);
  return expected !== null && expected === canonical(after, file, project);
};

/** Opraví 1 Taskfile. Když všechny opravy najednou neprojdou pojistkou, zkusí je po jednom pravidle. */
async function fixFile(root: string, project: Project, file: string): Promise<string> {
  const before = project.read(file);
  const all = await lintFile(root, project, file, {}, true);
  if (isSafe(before, all.text, file, project)) return all.text;
  let text = before;
  const fixable = new Set((await lintFile(root, project, file)).messages.flatMap(({ ruleId, fix }) => (fix && ruleId ? [ruleId] : [])));
  for (const rule of fixable) {
    const next = await lintFile(root, withTexts(project, new Map([[file, text]])), file, {}, (name) => name === rule);
    if (isSafe(text, next.text, file, project)) text = next.text;
  }
  return text;
}

export type Fixer = typeof fixFile;

const isSame = (a: Map<string, string>, b: Map<string, string>): boolean => a.size === b.size && [...a].every(([name, commands]) => b.get(name) === commands);

/** Opraví všechny Taskfile kromě `frozen`, dokud je co. Smazaná úloha může být poslední, kdo volal jinou. */
async function fixAll(root: string, project: Project, frozen: ReadonlySet<string>, fixer: Fixer): Promise<Map<string, string>> {
  const texts = new Map<string, string>();
  const files = [...new Set(tasksOf(project).files.map(({ file }) => file))].filter((file) => !frozen.has(file));
  for (let changed = true; changed; ) {
    const current = withTexts(project, texts);
    const fixed = await Promise.all(files.map(async (file) => [file, await fixer(root, current, file)] as const));
    changed = false;
    for (const [file, text] of fixed) {
      if (text === current.read(file)) continue;
      texts.set(file, text);
      changed = true;
    }
  }
  return texts;
}

/** Opravy, které nezmění, co úlohy dělají, a zkouška výsledku. Soubor, po jehož opravě Task sestaví jiné příkazy, zůstane beze změny. */
export async function fixTaskfiles(root: string, project: Project, fixer: Fixer = fixFile): Promise<{ texts: Map<string, string>; after: Snapshot }> {
  const before = await snapshot(root, project);
  const expected = commandsOf(before);
  const all = new Set(tasksOf(project).files.map(({ file }) => file));
  const frozen = new Set<string>();
  const attempt = async (skip: ReadonlySet<string>): Promise<{ texts: Map<string, string>; after: Snapshot; ok: boolean }> => {
    const texts = await fixAll(root, project, skip, fixer);
    const after = texts.size > 0 ? await snapshot(root, withTexts(project, texts)) : before;
    return { texts, after, ok: isSame(expected, commandsOf(after)) };
  };
  for (;;) {
    const made = await attempt(frozen);
    if (made.ok) return made;
    // Viníka najde zkouška každého souboru zvlášť. Když žádný sám nevadí, vadí dohromady a nezmění se nic.
    const guilty: string[] = [];
    for (const file of made.texts.keys()) if (!(await attempt(new Set([...all].filter((other) => other !== file)))).ok) guilty.push(file);
    for (const file of guilty.length > 0 ? guilty : made.texts.keys()) frozen.add(file);
  }
}
