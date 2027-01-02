import { readFileSync } from "node:fs";
import { join } from "node:path";
import { explain } from "./eslint.ts";
import { sessionContext, showContext } from "./markdown/context.ts";
import { kindOf, MAX_LINES, type Kind, type Project } from "./project/project.ts";
import { parseTaskfile } from "./taskfile/parse.ts";

export interface ShownFinding {
  rule: string;
  line: number;
  note: string;
  isError: boolean;
}

export interface Result {
  file: string;
  lines: number;
  /** Počet řádků před opravou, když se soubor opravil. */
  before?: number;
  /** Text před opravou. */
  source?: string;
  findings: ShownFinding[];
}

/** Kolik nálezů 1 pravidla se u souboru vypíše celých. */
const SHOWN = 5;
/** Nálezy po řádcích. Z pravidla, které je v souboru porušené mockrát, jen prvních pár a počet dalších. */
function showFindings(findings: ShownFinding[]): string[] {
  const groups = Map.groupBy(findings, ({ rule }) => rule);
  const rows = findings.filter((finding) => (groups.get(finding.rule) ?? []).indexOf(finding) < SHOWN);
  return [
    ...rows.map(({ rule, line, note, isError }) => `- ${isError ? "CHYBA" : "VAROVÁNÍ"} ${rule}, řádek ${line}: ${note}`),
    ...[...groups].filter(([, all]) => all.length > SHOWN).map(([rule, all]) => `- ${rule}: a dalších ${all.length - SHOWN}`),
  ];
}

/** Komentáře, které oprava z Taskfile smazala. Jinde už nejsou, proto celé. */
function showComments(before: string, after: string): string[] {
  const left = new Set(parseTaskfile(after)?.ast.comments.map(({ value }) => value));
  const rows = before.split("\n");
  const gone = (parseTaskfile(before)?.ast.comments ?? []).filter(({ value }) => !left.has(value));
  return gone.map(({ value, loc }) => {
    const about = rows.slice(loc.start.line - 1).find((row) => !/^\s*(?:#|$)/u.test(row))?.trim() ?? "";
    return `- \`${about.slice(0, 60)}\`: ${value.replace(/^#*\s*/u, "")}`;
  });
}

/** Nálezy po souborech a pod nimi jednou každé porušené pravidlo i s opravou. */
export function report(results: Result[], project: Project, dry?: { checked: number; skipped: string[] }): string {
  const out = [showContext(sessionContext(project)), ""];
  for (const { file, lines, before, source, findings } of results) {
    if (findings.length === 0 && source === undefined) continue;
    out.push(`## ${file} (řádky: ${before === undefined || before === lines ? lines : `${before} → ${lines}`}, limit ${MAX_LINES[kindOf(file)]})`, "");
    if (source !== undefined) {
      const comments = file.endsWith(".md") ? [] : showComments(source, project.read(file));
      out.push("Opraveno automaticky, změny ukáže `git diff`.", "");
      if (comments.length) out.push("Smazané komentáře, to důležité z nich přenes do `desc` nebo `summary`:", "", ...comments, "");
    }
    if (findings.length) out.push(...showFindings(findings), "");
  }
  const all = results.flatMap(({ findings }) => findings);
  const broken = [...new Set(all.map(({ rule }) => rule))].sort();
  if (broken.length) out.push("## Porušená pravidla", "", ...broken.map((rule) => `- ${rule}: ${explain(rule).what} ${explain(rule).fix}`), "");
  const clean = results.filter(({ findings }) => findings.length === 0);
  if (clean.length) out.push(`Bez nálezů: ${clean.map(({ file }) => file).join(", ")}.`, "");
  if (dry) out.push(`Zkouška úloh bez spuštění: ${dry.checked} sestaveno.${dry.skipped.length ? ` Bez skutečných hodnot nejde posoudit: ${dry.skipped.join(", ")}.` : ""}`, "");
  const errors = all.filter(({ isError }) => isError).length;
  out.push(`Souborů: ${results.length}. Chyby: ${errors}. Varování: ${all.length - errors}.`);
  return out.join("\n");
}

const CHECKLISTS: [string, Kind[]][] = [["claudefile.md", ["claude"]], ["readmefile.md", ["readme"]], ["rulefile.md", ["rule"]], ["skillfile.md", ["skill"]], ["taskfile.md", ["taskfile", "included"]], ["docfile.md", ["doc"]]];

/** Kontrolní seznam pro každý druh souboru, který v projektu je. */
export const checklists = (files: string[]): string =>
  CHECKLISTS.flatMap(([name, kinds]) => {
    const own = files.filter((file) => kinds.includes(kindOf(file)));
    return own.length ? [`${readFileSync(join(import.meta.dir, "../checklists", name), "utf8").trim()}\n\nPlatí pro: ${own.map((file) => `\`${file}\``).join(", ")}`] : [];
  }).join("\n\n");
