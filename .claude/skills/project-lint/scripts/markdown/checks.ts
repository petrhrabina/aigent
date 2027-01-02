import { posix } from "node:path";
import type { Rule, SourceCode } from "eslint";
import type { Code, Heading, InlineCode, Link, Node, Root, Text } from "mdast";
import { BUDGET, formatNumber, MAP, orphans, sessionContext } from "./context.ts";
import { importsOf, nodesOf, rulePaths, type Import } from "./parse.ts";
import { expandBraces, resolveFrom } from "../project/paths.ts";
import { exists, isLivePattern, kindOf, MAX_LINES, skillFolder, type Kind, type Project } from "../project/project.ts";
import { hasTask, inNamespace } from "../taskfile/graph.ts";
import { tasksOf } from "../taskfile/parse.ts";

/** Pravidla pro markdown, která potřebují znát projekt, nebo tvar, který hotový plugin nezná. */

type Where = Node | Import | null;
export type Check = (input: { root: Root; file: string; project: Project; lines: string[] }, report: (where: Where, note: string) => void) => void;

/** Soubory, které CLAUDE.md musí načíst do každé session. */
const IMPORTS = ["README.md", "Taskfile.yml"];
const MAX_INTRO = 400;
const SHAPES: Record<string, string> = { heading: "nadpis", table: "tabulka", blockquote: "citace", code: "blok kódu", list: "další seznam", paragraph: "další text" };

const FILE = /\.(?:md|rs|ts|tsx|js|mjs|cjs|json|jsonc|ya?ml|toml|css|html|sh|sql|lock|txt|xml|plist|c|h|m|swift|metal|png|jpe?g|gif|svg|icns|pdf|wasm)$/iu;
/** Zdrojový kód projektu. */
const SOURCE = /\w\.(?:rs|ts)$/u;
const FILE_NAMES = /^(?:Dockerfile|LICENSE|CODEOWNERS)$/u;
/** Jména, která neznamenají soubor v kořeni: knihovny a `SKILL.md`, který má každý skill. */
const PRODUCT = /^(?:(?:node|next|react|vue|d3)\.js|SKILL\.md)$/iu;
const TASK_NAME = /^[a-z][\w-]*(?::[\w*-]+)*$/u;

/** Texty, které zmiňují i soubory, které v projektu nejsou. */
const LOOSE: Kind[] = ["doc", "skill", "agent", "extra"];

/** Důvod, proč cesta ve zpětných apostrofech nesedí. Null, když sedí nebo když to cesta není. */
export function backtickProblem(span: string, file: string, project: Project): string | null {
  const path = span.replace(/:\d+(?::\d+)?$/u, "");
  if (path === "" || /[\s*?{}[\]<>()$=;!|,"'\\]|::|^[-@#%&+]|^[\w+.-]+:/u.test(path)) return null;
  if (/path\/to|xxx/iu.test(path) || path.split("/").some((part) => /^(?:foo|bar|baz|example|\.{3})$/iu.test(part))) return null;
  // `~/.aplikace` jsou data za běhu. Jiná cesta v domovské složce je z počítače jednoho člověka.
  if (/^(?:~\/(?!\.)|\/Users\/|\/home\/)/u.test(path)) return "platí jen na jednom počítači";
  if (/^[/~]/u.test(path)) return null;

  const folder = path.endsWith("/");
  const target = posix.normalize(path).replace(/\/$/u, "");
  const first = target.split("/")[0];
  if (LOOSE.includes(kindOf(file))) {
    const own = skillFolder(file);
    if (own !== null && exists(project, `${own}/${target}`)) return null;
    // Dokument i skill mluví i o souborech uživatele a za běhu. Jistá je jen cesta od kořene a zdrojový soubor, ten smí mít cestu zkrácenou.
    if (!(path.includes("/") && project.dirs.has(first)) && !SOURCE.test(path)) return null;
    const known = exists(project, target) || [...project.files].some((item) => item.endsWith(`/${target}`));
    return known || project.ignored(path) ? null : "neexistuje";
  }

  if (folder ? project.dirs.has(target) : project.files.has(target)) return null;
  // Samotné `docs` může být slovo nebo crate.
  if (project.dirs.has(target)) return !/[/.]/u.test(path) ? null : `je to složka, patří za ni lomítko: \`${path}/\``;
  // `origin/main`, `text/html`, `Vue.js` ani `.vue` cesta není.
  const looksLikePath = path.includes("/")
    ? folder || first === ".." || project.dirs.has(first) || FILE.test(path)
    : FILE_NAMES.test(path) || (FILE.test(path) && /^\w/u.test(path) && !PRODUCT.test(path)) || /^\.env(?:\.|$)/u.test(path);
  if (!looksLikePath || project.ignored(path)) return null;
  return folder ? "složka neexistuje" : "soubor neexistuje";
}

const SCRATCH = /^[._]*(?:tmp|temp|var|cache|logs?|debug|dist|build|out|coverage|node_modules|target|to[_-]delete|trash|backup)$/iu;

/** Název úlohy v textu: `task název`, nebo název se jmenným prostorem z `includes`. */
function taskName(text: string, isCode: boolean, file: string, project: Project): string | null {
  const words = text.trim().replace(/^\$\s+/u, "").split(/\s+/u);
  const called = words[0] === "task";
  const name = called ? words[1] : words.length === 1 && !isCode ? words[0] : undefined;
  if (name === undefined || !TASK_NAME.test(name)) return null;
  // Dokument smí zmínit úlohu jiného repozitáře (`task setup`). Název se jmenným prostorem patří sem.
  const ours = called && (name.includes(":") || kindOf(file) !== "doc");
  return ours || inNamespace(tasksOf(project), name) ? name : null;
}

export const MARKDOWN_CHECKS: Record<string, Check> = {
  "claude-shape": ({ root }, report) => {
    const [intro, bullets, ...rest] = root.children.filter((node) => node.type !== "html" && !(node.type === "heading" && node.depth === 1));
    if (intro?.type !== "paragraph") report(intro ?? null, "nezačíná odstavcem o důvodu existence projektu");
    else {
      const size = (intro.position?.end.offset ?? 0) - (intro.position?.start.offset ?? 0);
      if (size > MAX_INTRO) report(intro, `odstavec má ${size} znaků, limit ${MAX_INTRO}`);
    }
    if (bullets && (bullets.type !== "list" || bullets.ordered)) report(bullets, `za odstavcem není odrážkový seznam, je tu ${SHAPES[bullets.type] ?? bullets.type}`);
    for (const node of rest) report(node, `${SHAPES[node.type] ?? node.type} navíc`);
  },
  "claude-import": ({ root, file, project }, report) => {
    const bullets = root.children.flatMap((node) => (node.type === "list" ? node.children : []));
    const seen = new Set<string>();
    for (const bullet of bullets) {
      const imports = importsOf(bullet, file, project);
      if (imports.length !== 1) report(bullet, `importů v odrážce: ${imports.length}`);
      for (const found of imports) {
        const path = resolveFrom(file, found.target);
        if (seen.has(path)) report(found, `@${found.target} se opakuje`);
        if (project.dirs.has(path)) report(found, `@${found.target} je složka, nenačte se`);
        seen.add(path);
      }
    }
    for (const node of root.children) if (node.type !== "list") for (const found of importsOf(node, file, project)) report(found, `@${found.target} je mimo seznam`);
    for (const path of IMPORTS) if (!seen.has(path)) report(null, `v seznamu chybí @${path}`);
  },
  "readme-title": ({ root, project: { name } }, report) => {
    const title = nodesOf<Heading>(root, "heading").find(({ depth }) => depth === 1);
    if (name === null) report(null, "v Cargo.toml chybí `workspace.metadata.name` i `package.name`");
    else if (!title) report(null, `chybí nadpis \`# ${name}\``);
    else if (!nodesOf<Text>(title, "text").some(({ value }) => value.includes(name))) report(title, `má obsahovat „${name}“`);
  },
  "import-outside": ({ root, file, project }, report) => {
    for (const found of importsOf(root, file, project)) if (project.files.has(resolveFrom(file, found.target))) report(found, `@${found.target}`);
  },
  "ref-alias": ({ root, file, project }, report) => {
    for (const found of importsOf(root, file, project)) {
      const path = resolveFrom(file, found.target);
      if (/^[/~]/u.test(found.target)) report(found, `@${found.target}, není relativní`);
      else if (!exists(project, path)) report(found, `@${found.target}, ${project.ignored(path) ? "git ho ignoruje, jinde nebude" : "neexistuje"}`);
    }
  },
  "ref-ignored": ({ root, file, project }, report) => {
    for (const node of [...nodesOf<Link>(root, "link"), ...nodesOf<Link>(root, "image" as "link")]) {
      const path = resolveFrom(file, node.url.replace(/[?#].*$/u, ""));
      if (!/^(?:[a-z][a-z\d+.-]*:|[/~#])/iu.test(node.url) && !exists(project, path) && project.ignored(path)) report(node, node.url);
    }
  },
  "ref-backtick": ({ root, file, project }, report) => {
    for (const node of nodesOf<InlineCode>(root, "inlineCode")) {
      const problem = backtickProblem(node.value, file, project);
      if (problem) report(node, `\`${node.value}\`, ${problem}`);
    }
  },
  "ref-task": ({ root, file, project }, report) => {
    const mentions = [...nodesOf<InlineCode>(root, "inlineCode"), ...nodesOf<Code>(root, "code")].flatMap((node) => node.value.split("\n").map((text) => ({ node, name: taskName(text, node.type === "code", file, project) })));
    for (const { node, name } of mentions) if (name !== null && !hasTask(tasksOf(project), name)) report(node, name);
  },
  "no-scratch": ({ root, project }, report) => {
    for (const node of nodesOf<InlineCode>(root, "inlineCode")) {
      const path = node.value.replace(/^\.?\//u, "");
      const first = path.split("/")[0] ?? "";
      if (!path.includes("/") || /\s/u.test(path) || !/^[\w.@-]+$/u.test(first)) continue;
      if ((SCRATCH.test(first) && !project.dirs.has(first)) || project.ignored(path)) report(node, node.value);
    }
  },
  "rule-paths": ({ root, project }, report) => {
    const paths = rulePaths(root);
    if (paths.length === 0) report(null, "chybí `paths`");
    for (const part of paths.flatMap(expandBraces)) if (!isLivePattern(part, project)) report(null, `${part} nic nenajde`);
  },
  "claude-nested": ({ project }, report) => {
    for (const path of [...project.files].sort()) if (path.endsWith("/CLAUDE.md") && !/(?:^|\/)(?:data|fixtures|testdata|tests?)\//u.test(path)) report(null, path);
  },
  // Vestavěné `max-lines` na markdown nefunguje.
  "markdown-length": ({ root, file, lines }, report) => {
    const limit = MAX_LINES[kindOf(file)];
    const body = root.children.filter((node) => node.type !== "yaml");
    const size = lines.slice((body[0]?.position?.start.line ?? 1) - 1, body.at(-1)?.position?.end.line ?? 0).length;
    if (size > limit) report(null, `${size} řádků, limit ${limit}`);
  },
  "context-budget": ({ project }, report) => {
    const { files, total } = sessionContext(project);
    const largest = [...files].sort((a, b) => b.chars - a.chars).map(({ file, chars }) => `${file} ${formatNumber(chars)}`);
    if (total > BUDGET) report(null, `${formatNumber(total)} znaků, rozpočet ${formatNumber(BUDGET)}: ${largest.join(", ")}`);
  },
  "doc-orphan": ({ file, project }, report) => {
    if (orphans(project).has(file)) report(null, `z ${MAP} se k němu nedá dojít`);
  },
};

export const toRules = (checks: Record<string, Check>, project: Project, pathOf: (filename: string) => string): Record<string, Rule.RuleModule> =>
  Object.fromEntries(
    Object.entries(checks).map(([name, check]) => [
      name,
      {
        meta: { type: "problem", schema: [] },
        create: ({ sourceCode, filename, report }) => ({
          root(node: unknown) {
            check({ root: node as Root, file: pathOf(filename), project, lines: sourceCode.lines }, (where, message) => report({ loc: locOf(where, sourceCode), message }));
          },
        }),
      } satisfies Rule.RuleModule,
    ]),
  );

/** Import se ukáže na svém řádku, i když je v delším odstavci. */
function locOf(where: Where, { lines }: SourceCode): { line: number; column: number } {
  if (where === null) return { line: 1, column: 0 };
  const node = "target" in where ? where.node : where;
  const line = node.position?.start.line ?? 1;
  if (!("target" in where)) return { line, column: (node.position?.start.column ?? 1) - 1 };
  const own = line + where.node.value.slice(0, where.index).split("\n").length - 1;
  return { line: own, column: Math.max(0, (lines[own - 1] ?? "").indexOf("@")) };
}
