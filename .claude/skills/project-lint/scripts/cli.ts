import { writeFileSync } from "node:fs";
import { join, posix } from "node:path";
import { explain, lintFile } from "./eslint.ts";
import { fixTaskfiles } from "./fix.ts";
import { findRoot, kindOf, loadProject, REQUIRED, type Project } from "./project/project.ts";
import { checklists, report, type Result } from "./report.ts";
import { dryRun } from "./taskfile/dry-run.ts";
import { parseTaskfile, tasksOf } from "./taskfile/parse.ts";

/** Dokument mimo CLAUDE.md, README.md a pravidla. Historie změn smí zmínit i to, co už není. */
function isDoc(path: string, taskfiles: ReadonlySet<string>): boolean {
  if (!path.endsWith(".md") || REQUIRED.includes(path) || path === "CHANGELOG.md") return false;
  if (!path.includes("/") || path.startsWith("docs/") || path.startsWith(".github/")) return true;
  return posix.basename(path) === "README.md" && taskfiles.has(posix.join(posix.dirname(path), "Taskfile.yml"));
}

/** Všechny kontrolované soubory v pořadí výpisu. Povinné jsou tu, i když chybí. */
export function projectFiles(project: Project): string[] {
  const all = [...project.files].sort();
  const taskfiles = tasksOf(project).files.map(({ file }) => file);
  return [...new Set([
    "CLAUDE.md",
    "README.md",
    ...all.filter((path) => path.startsWith(".claude/rules/") && path.endsWith(".md")),
    ...all.filter((path) => path.startsWith(".claude/") && path.endsWith(".md")),
    "Taskfile.yml",
    ...taskfiles,
    ...all.filter((path) => isDoc(path, new Set(taskfiles))),
  ])];
}

/** Řádky bez frontmatteru, stejně je počítá limit. */
const countLines = (text: string): number => text.replace(/^---\n[\s\S]*?\n---\n/u, "").trim().split("\n").length;
const cut = (text: string): string => (text.length > 70 ? `${text.slice(0, 70)}…` : text);

export async function check(root: string, { fix = false, web = false } = {}): Promise<{ results: Result[]; text: string }> {
  let project = loadProject(root);
  const sources = new Map<string, string>();
  const write = (file: string, text: string): void => {
    sources.set(file, project.read(file));
    writeFileSync(join(root, file), text);
  };
  const hasTaskfile = project.files.has("Taskfile.yml") && parseTaskfile(project.read("Taskfile.yml")) !== null;
  const fixed = fix && hasTaskfile ? await fixTaskfiles(root, project) : undefined;
  for (const [file, text] of fixed?.texts ?? []) write(file, text);
  for (const file of fix ? projectFiles(project) : []) {
    if (!project.files.has(file) || !["claude", "rule"].includes(kindOf(file))) continue;
    const { text } = await lintFile(root, project, file, {}, true);
    if (text !== project.read(file)) write(file, text);
  }
  // Oprava změnila soubory na disku, projekt se musí načíst znovu.
  if (sources.size > 0) project = loadProject(root);

  const dry = hasTaskfile ? await dryRun(root, project, fixed?.after) : undefined;
  const results = await Promise.all(projectFiles(project).map((file) => lintOne(file)));
  async function lintOne(file: string): Promise<Result> {
    if (!project.files.has(file)) return { file, lines: 0, findings: [{ rule: "missing-file", line: 1, note: file, isError: true }] };
    const { text, messages } = await lintFile(root, project, file, { dry: dry?.findings ?? [], web });
    const rows = text.split("\n");
    const findings = messages.map(({ ruleId, line, message, severity }) => {
      const rule = (ruleId ?? "syntaxe").replace(/^project\//u, "");
      // Obecná hláška se vysvětlí jednou dole, tady je užitečnější samotný řádek.
      const isGeneric = message === explain(rule).what || rule.endsWith("max-len");
      return { rule, line: line ?? 1, note: cut(isGeneric ? (rows[line - 1] ?? "").trim() : message), isError: severity === 2 || ruleId === null };
    });
    const source = sources.get(file);
    return { file, lines: countLines(text), findings, ...(source === undefined ? {} : { source, before: countLines(source) }) };
  }
  return { results, text: report(results, project, dry) };
}

const FLAGS = ["--fix", "--web", "--exit-zero", "--checklists"];

export async function main(args: string[]): Promise<number> {
  const exitZero = args.includes("--exit-zero");
  try {
    const wrong = args.find((arg) => !FLAGS.includes(arg));
    if (wrong !== undefined) throw new Error(`neznámý argument ${wrong}, jsou jen ${FLAGS.join(", ")}`);
    const root = findRoot(process.cwd());
    if (args.includes("--checklists")) {
      console.log(checklists(projectFiles(loadProject(root))));
      return 0;
    }
    const { results, text } = await check(root, { fix: args.includes("--fix"), web: args.includes("--web") });
    console.log(text);
    return !exitZero && results.some(({ findings }) => findings.some(({ isError }) => isError)) ? 1 : 0;
  } catch (error) {
    console.log(`project-lint selhal: ${error instanceof Error ? error.message : String(error)}`);
    return exitZero ? 0 : 2;
  }
}
