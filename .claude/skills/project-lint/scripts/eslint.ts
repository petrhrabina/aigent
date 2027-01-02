import { join, relative } from "node:path";
import markdown from "@eslint/markdown";
import { ESLint, type Linter, type Rule } from "eslint";
import schemaValidator from "eslint-plugin-json-schema-validator";
import links from "eslint-plugin-markdown-links";
import style from "eslint-plugin-markdown-preferences";
import yml from "eslint-plugin-yml";
import { builtinRules } from "eslint/use-at-your-own-risk";
import { MARKDOWN_CHECKS, toRules } from "./markdown/checks.ts";
import { MARKDOWN_RULES } from "./markdown/rules.ts";
import { kindOf, type FileFinding, type Kind, type Project } from "./project/project.ts";
import type { RuleEntry } from "./rule.ts";
import { SKILL_CHECKS } from "./skill/checks.ts";
import { SKILL_RULES } from "./skill/rules.ts";
import { taskRules } from "./taskfile/checks.ts";
import { TASKFILE_RULES } from "./taskfile/rules.ts";

/** Všechna pravidla: společná a ta, která má každý druh souboru ve své složce. */
export const RULES: Record<string, RuleEntry> = {
  "missing-file": {
    kinds: [],
    what: "Povinný soubor v projektu není.",
    fix: "Založ ho. Co v něm má být, říká jeho kontrolní seznam.",
  },
  ...MARKDOWN_RULES,
  ...SKILL_RULES,
  ...TASKFILE_RULES,
};

/** Úprava markdownu, který skript smí přepsat. README a dokumenty mají vlastní formátování. */
const STYLE: Linter.RulesRecord = Object.fromEntries(
  ["atx-heading-closing-sequence", "bullet-list-marker-style", "level1-heading-style", "level2-heading-style", "no-multiple-empty-lines", "no-trailing-spaces", "padding-line-between-blocks", "table-pipe-spacing"].map((name) => [`md-style/${name}`, "error"]),
);
const STYLE_FIX = "Opraví `--fix`.";

/** Co znamená nález a co s ním. Neznámé pravidlo je úprava formátu. */
export const explain = (rule: string): { what: string; fix: string } => RULES[rule] ?? { what: "Soubor není naformátovaný.", fix: STYLE_FIX };

const restrict = builtinRules.get("no-restricted-syntax");
const isOwn = (name: string): boolean => !name.includes("/") && name !== "max-lines";

/** Pravidlo, které jen ukáže nálezy zjištěné předem. */
const listed = (name: string, findings: FileFinding[], pathOf: (filename: string) => string): Rule.RuleModule => ({
  meta: { type: "problem", schema: [] },
  create: ({ filename, report }) => ({
    Program() {
      for (const { rule, file, line, excerpt } of findings) if (rule === name && file === pathOf(filename)) report({ loc: { line, column: 0 }, message: excerpt });
    },
  }),
});

export interface Settings {
  /** Nálezy ze zkoušky úloh. */
  dry?: FileFinding[];
  web?: boolean;
}

/** Nastavení ESLintu pro 1 druh souboru. */
export function configFor(kind: Kind, root: string, project: Project, { dry = [], web = false }: Settings = {}): Linter.Config[] {
  const pathOf = (filename: string): string => relative(root, filename).replaceAll("\\", "/");
  const own = { ...toRules({ ...MARKDOWN_CHECKS, ...SKILL_CHECKS }, project, pathOf), ...taskRules(project, pathOf) };
  const active = Object.entries(RULES).filter(([, entry]) => entry.kinds.includes(kind) && (web || !entry.web));
  const local = Object.fromEntries(active.filter(([name]) => isOwn(name)).map(([name, { select }]) => [name, select ? restrict : (own[name] ?? listed(name, dry, pathOf))]));
  const rules = Object.fromEntries(
    active.map(([name, { select, options, warn, what }]) => [
      isOwn(name) ? `project/${name}` : name,
      [warn ? "warn" : "error", ...(select ? select.map((selector) => ({ selector, message: what })) : (options?.(kind) ?? []))],
    ]),
  );
  const isMarkdown = kind !== "taskfile" && kind !== "included";
  const plugins = { project: { rules: local }, yml, markdown, links, "md-style": style, schema: schemaValidator };
  return [
    {
      files: isMarkdown ? ["**/*.md"] : ["**/*.yml", "**/*.yaml"],
      plugins,
      language: isMarkdown ? "markdown/gfm" : "yml/yaml",
      ...(isMarkdown ? { languageOptions: { frontmatter: "yaml" } } : {}),
      // V Taskfile nesmí být komentář žádný, ani ten, který vypíná pravidlo.
      linterOptions: { noInlineConfig: !isMarkdown, reportUnusedDisableDirectives: "error" },
      rules: { ...(kind === "claude" || kind === "rule" ? STYLE : {}), ...rules },
    } as Linter.Config,
  ];
}

/** ESLint pro 1 druh souboru. Nastavení projektu nečte, platí jen to zdejší. */
export const linterFor = (kind: Kind, root: string, project: Project, settings?: Settings, fix: boolean | ((rule: string) => boolean) = false): ESLint =>
  new ESLint({
    cwd: root,
    overrideConfigFile: true,
    overrideConfig: configFor(kind, root, project, settings),
    fix: typeof fix === "function" ? ({ ruleId }) => fix(ruleId ?? "") : fix,
  });

export interface Linted {
  text: string;
  messages: Linter.LintMessage[];
}

/** Zkontroluje 1 soubor. S `fix` vrátí i opravený text, na disk nic nezapíše. */
export async function lintFile(root: string, project: Project, file: string, settings: Settings = {}, fix: boolean | ((rule: string) => boolean) = false): Promise<Linted> {
  const source = project.read(file);
  const [result] = await linterFor(kindOf(file), root, project, settings, fix).lintText(source, { filePath: join(root, file) });
  return { text: result?.output ?? source, messages: result?.messages ?? [] };
}
