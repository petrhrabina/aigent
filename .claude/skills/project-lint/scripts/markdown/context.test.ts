import { describe, expect, test } from "bun:test";
import { formatNumber, orphans, sessionContext, showContext } from "./context.ts";
import { createProject, type Project } from "../project/project.ts";

const make = (files: Record<string, string>): Project => createProject(Object.keys(files), (path) => files[path], () => false);
const tree = (files: Record<string, string>): string[] => sessionContext(make(files)).files.map(({ file, depth }) => `${depth} ${file}`);
const lost = (files: Record<string, string>): string[] => [...orphans(make(files))].sort();

const BASE = { "CLAUDE.md": "- a @README.md\n- b @Taskfile.yml\n", "README.md": "# X\n", "Taskfile.yml": "version: '3'\n", "src/a.rs": "" };

describe("co se načte do každé session", () => {
  test("importy i vnořené, každý soubor jednou a bez kruhu", () => {
    expect(tree({ ...BASE, "README.md": "Viz @docs/a.md a @CLAUDE.md\n", "docs/a.md": "Viz @b.md, @../README.md\n", "docs/b.md": "" })).toEqual([
      "0 CLAUDE.md", "1 README.md", "2 docs/a.md", "3 docs/b.md", "1 Taskfile.yml",
    ]);
  });

  test("import v kódu, složka a soubor, který není, se nepočítají", () => {
    expect(tree({ "CLAUDE.md": "`@a.md` @docs/ @gone.md\n\n```\n@a.md\n```\n", "a.md": "", "docs/x.md": "" })).toEqual(["0 CLAUDE.md"]);
  });

  test("hlouběji než 4 úrovně se nenačte nic", () => {
    const chain = Object.fromEntries(Array.from({ length: 7 }, (_, i) => [`${i}.md`, `@${i + 1}.md\n`]));
    expect(tree({ "CLAUDE.md": "@1.md\n", ...chain })).toEqual(["0 CLAUDE.md", "1 1.md", "2 2.md", "3 3.md", "4 4.md"]);
  });

  test("platí nejkratší cesta k souboru, i když je v textu až druhá", () => {
    expect(tree({ "CLAUDE.md": "@1.md @4.md\n", "1.md": "@2.md", "2.md": "@3.md", "3.md": "@4.md", "4.md": "@5.md", "5.md": "" })).toEqual([
      "0 CLAUDE.md", "1 1.md", "2 2.md", "3 3.md", "1 4.md", "2 5.md",
    ]);
  });

  test.each([
    ["**/*", true], ["**", true], ["{src/**,*,.claude/**}", true], ["src/**", false], ["*.md", false], ["**/*.{rs,md}", false],
  ])("pravidlo s paths %s", (paths, expected) => {
    expect(tree({ ...BASE, ".claude/rules/x.md": `---\npaths: "${paths}"\n---\n- a\n` }).includes("0 .claude/rules/x.md")).toBe(expected);
  });

  test("pravidlo bez paths se načte vždy", () => expect(tree({ ...BASE, ".claude/rules/x.md": "- a\n" })).toContain("0 .claude/rules/x.md"));

  test("ze skillu se počítá popis, jen když ho smí spustit agent", () => {
    const skill = (head: string): string => `---\nname: a\ndescription: abc\n${head}---\n\nText.\n`;
    const files = { ".claude/skills/a/SKILL.md": skill("when_to_use: de\n"), ".claude/skills/b/SKILL.md": skill("disable-model-invocation: true\n") };
    expect(sessionContext(make(files)).files).toEqual([{ file: ".claude/skills/a/SKILL.md (popis)", chars: 5, depth: 0 }]);
  });

  test("frontmatter a komentáře se nepočítají", () => {
    const { total } = sessionContext(make({ "CLAUDE.md": "<!-- poznámka -->\nabc\n", ".claude/rules/x.md": "---\npaths: '**/*'\n---\n\nžluť\n" }));
    expect(total).toBe(7);
  });
});

  test("výpis stromu", () => {
    expect(showContext(sessionContext(make({ ...BASE, "README.md": "x".repeat(1234) })))).toBe(
      "## Kontext každé session\n\nCelkem 1 278 z 8 000 znaků.\n\n- CLAUDE.md: 32\n  - README.md: 1 234\n  - Taskfile.yml: 12",
    );
    expect([7, 1000, 1234567].map(formatNumber)).toEqual(["7", "1 000", "1 234 567"]);
  });

test("osiřelý dokument", () => {
  const docs = { "docs/a.md": "[b](b/c.md#cast)", "docs/b/c.md": "", "docs/guide/README.md": "[d](<d e.md>)", "docs/guide/d e.md": "", "docs/lost.md": "[a](a.md)", "docs/code.md": "", "notes/x.md": "" };
  const readme = "# X\n\n[a](docs/a.md) [průvodce](docs/guide/) `docs/lost.md`\n\n```md\n[x](docs/code.md)\n```\n";
  expect(lost({ ...BASE, ...docs, "README.md": readme })).toEqual(["docs/code.md", "docs/lost.md"]);
  expect(lost({ "docs/a.md": "" })).toEqual([]);
});
