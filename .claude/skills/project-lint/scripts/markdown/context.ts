import { frontOf, importsOf, linksOf, parseMarkdown, rulePaths } from "./parse.ts";
import { resolveFrom } from "../project/paths.ts";
import { coversProject, kindOf, type Project } from "../project/project.ts";

/** Nejvyšší počet znaků, které se načtou do každé session. */
export const BUDGET = 8_000;
/** Hlouběji Claude Code importy nenačte. */
const MAX_DEPTH = 4;
const ENTRY = "CLAUDE.md";
export const MAP = "README.md";

export interface ContextFile {
  file: string;
  chars: number;
  /** 0 má CLAUDE.md a pravidla, jeho importy 1. */
  depth: number;
}

export interface SessionContext {
  /** V pořadí stromu: pod každým souborem jsou jeho importy. Pravidla jsou na konci. */
  files: ContextFile[];
  total: number;
}

/** Znaky, které agent uvidí. Komentáře a frontmatter Claude Code odstraní. */
const charsOf = (text: string): number => [...text.replace(/^---\n[\s\S]*?\n---\n/u, "").replace(/^<!--[\s\S]*?-->\n?/gmu, "").trim()].length;

/** Popis skillu v seznamu, ze kterého si agent vybírá. Skill, který smí spustit jen uživatel, v něm není. */
function listedChars(text: string): number {
  const front = frontOf(parseMarkdown(text)) ?? {};
  if (/^(?:true|yes|on|1)$/iu.test(String(front["disable-model-invocation"]))) return 0;
  return [...[front.description, front.when_to_use].filter((value) => typeof value === "string").join("")].length;
}

/** Co se načte do každé session: CLAUDE.md, jeho importy, pravidla, která platí pro všechny soubory, a popisy skillů. */
export function sessionContext(project: Project): SessionContext {
  const children = new Map<string, string[]>();
  const seen = new Set<string>();
  // Po úrovních, aby soubor importovaný z více míst měl tu nejmenší hloubku.
  let level = project.files.has(ENTRY) ? [ENTRY] : [];
  for (const file of level) seen.add(file);
  for (let depth = 0; depth < MAX_DEPTH && level.length > 0; depth++) {
    const next: string[] = [];
    for (const file of level) {
      const found = importsOf(parseMarkdown(project.read(file)), file, project).map(({ target }) => resolveFrom(file, target));
      const own = [...new Set(found)].filter((path) => project.files.has(path) && !seen.has(path));
      for (const path of own) seen.add(path);
      children.set(file, own);
      next.push(...own);
    }
    level = next;
  }

  const files: ContextFile[] = [];
  const visit = (file: string, depth: number): void => {
    files.push({ file, chars: charsOf(project.read(file)), depth });
    for (const child of children.get(file) ?? []) visit(child, depth + 1);
  };
  if (project.files.has(ENTRY)) visit(ENTRY, 0);
  for (const file of [...project.files].sort()) {
    if (!file.startsWith(".claude/rules/") || !file.endsWith(".md") || seen.has(file)) continue;
    const paths = rulePaths(parseMarkdown(project.read(file)));
    if (paths.length === 0 || coversProject(paths, project)) visit(file, 0);
  }
  for (const file of [...project.files].sort()) {
    const chars = kindOf(file) === "skill" ? listedChars(project.read(file)) : 0;
    if (chars > 0) files.push({ file: `${file} (popis)`, chars, depth: 0 });
  }
  return { files, total: files.reduce((sum, { chars }) => sum + chars, 0) };
}

const known = new WeakMap<Project, Set<string>>();

/** Dokumenty v `docs/`, ke kterým se z README.md nedá dojít. */
export function orphans(project: Project): Set<string> {
  const done = known.get(project);
  if (done) return done;
  const seen = new Set<string>();
  const queue = [MAP];
  for (const file of queue) {
    if (seen.has(file) || !project.files.has(file) || !file.endsWith(".md")) continue;
    seen.add(file);
    // Odkaz na složku otevře její README.md.
    for (const path of linksOf(parseMarkdown(project.read(file)), file)) queue.push(project.dirs.has(path) ? `${path}/README.md` : path);
  }
  // Bez README.md by byl osiřelý každý dokument, chybějící soubor se hlásí jinde.
  const lost = new Set(project.files.has(MAP) ? [...project.files].filter((file) => file.startsWith("docs/") && file.endsWith(".md") && !seen.has(file)) : []);
  known.set(project, lost);
  return lost;
}

export const formatNumber = (value: number): string => String(value).replace(/\B(?=(?:\d{3})+$)/gu, " ");

/** Strom souborů, které se načtou, se součtem. */
export const showContext = ({ files, total }: SessionContext): string =>
  [
    "## Kontext každé session",
    "",
    `Celkem ${formatNumber(total)} z ${formatNumber(BUDGET)} znaků.`,
    "",
    ...files.map(({ file, chars, depth }) => `${"  ".repeat(depth)}- ${file}: ${formatNumber(chars)}`),
  ].join("\n");
