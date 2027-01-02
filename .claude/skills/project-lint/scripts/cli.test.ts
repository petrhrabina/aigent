import { afterAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { projectFiles } from "./cli.ts";
import { lintFile } from "./eslint.ts";
import { fixTaskfiles, isSafe, type Fixer } from "./fix.ts";
import { findRoot, loadProject } from "./project/project.ts";
import { checklists } from "./report.ts";
import { createOnDisk, makeProject, type Files } from "./testing.ts";

// Testy pouštějí celý skript nebo Task, na vytíženém stroji nestačí výchozích 5 s.
setDefaultTimeout(60_000);

const folders: string[] = [];
afterAll(() => folders.forEach((folder) => rmSync(folder, { recursive: true })));

function create(files: Files): string {
  const root = createOnDisk(files);
  folders.push(root);
  return root;
}

const HEAD = "version: '3'\n\n";

/** Opravené soubory. Disk se nezmění a druhý běh už nic nenajde. */
async function fixAll(files: Files, fixer?: Fixer): Promise<Files> {
  const root = create(files);
  const texts = Object.fromEntries((await fixTaskfiles(root, loadProject(root), fixer)).texts);
  expect(Object.keys(files).map((name) => readFileSync(join(root, name), "utf8"))).toEqual(Object.values(files));
  if (!fixer) {
    const again = create({ ...files, ...texts });
    expect([...(await fixTaskfiles(again, loadProject(again))).texts]).toEqual([]);
  }
  return texts;
}
const fix = async (body: string): Promise<string> => (await fixAll({ "Taskfile.yml": HEAD + body }))["Taskfile.yml"]?.slice(HEAD.length) ?? "beze změny";

describe("oprava Taskfile", () => {
  test.each([
    [
      "všechno najednou",
      "tasks:\n  # Interní.\n  b:\n    internal: true\n    cmds:\n      - y {{ .X }}\n  a:\n    # Příkaz.\n    cmd: |\n      x\n\n      y\n    vars: { X: 1, Z: 2 }\n    # Příprava.\n    deps: [{ task: b, vars: { X: '{{.X}}' } }]\n    desc: Co\n\n\n  c: { internal: true, cmd: { task: d } }\n\n  d: { internal: true, cmd: z }\n\nvars:\n  LOST: 1\n",
      "tasks:\n  a:\n    desc: Co\n    deps: [{ task: b, vars: { X: '{{.X}}' } }]\n    vars: { X: 1 }\n    cmd: |\n      x\n\n      y\n\n  b:\n    internal: true\n    cmd: y {{.X}}\n",
    ],
    ["pořadí sekcí", "tasks:\n  a: x {{.X}}\n\nvars:\n  X: 1\n", "vars:\n  X: 1\n\ntasks:\n  a: x {{.X}}\n"],
    ["čistý soubor", "vars:\n  X: 1\n\ntasks:\n  a: x {{.X}}\n", "beze změny"],
    ["kotva před svým použitím zůstane", "tasks:\n  b:\n    internal: true\n    sources: &src [x.ts]\n    cmd: x\n\n  a:\n    deps: [b]\n    sources: *src\n    cmd: y\n", "beze změny"],
    ["kotva nebrání ostatním opravám", "tasks:\n  b:\n    internal: true\n    sources: &src [x.ts]\n    cmd: x\n\n  a:\n    deps: [b]\n    sources: *src\n    cmds: [y]\n", "tasks:\n  b:\n    internal: true\n    sources: &src [x.ts]\n    cmd: x\n\n  a:\n    deps: [b]\n    sources: *src\n    cmd: y\n"],
  ])("%s", async (_, body, expected) => expect(await fix(body)).toBe(expected));

  test("rozebraný YAML smí mít jiné jen to, co oprava mění", () => {
    const text = `${HEAD}vars: { X: 1, Y: 2 }\n\ntasks:\n  a: { desc: b, cmds: ['x {{.X}} {{.Y}}'] }\n\n  c: y\n\n  d: { internal: true, cmd: z }\n`;
    const safe = (from: string, to: string): boolean => isSafe(text, text.replace(from, to), "Taskfile.yml", makeProject({ "Taskfile.yml": text }));
    expect([safe("cmds: ['x {{.X}} {{.Y}}']", "cmd: 'x {{ .X }} {{.Y}}'"), safe("  c: y", "  # k\n  c: y"), safe("  d: { internal: true, cmd: z }\n", "")]).toEqual([true, true, true]);
    expect([safe("['x", "['z"), safe("  c: y\n", ""), safe("X: 1, Y: 2", "Y: 2, X: 1"), safe("X: 1, ", ""), safe("desc: b", "nic: b"), safe("{ desc", "{{ desc")]).toEqual([false, false, false, false, false, false]);
  });

  test("změněný příkaz: soubor zůstane beze změny, ostatní se opraví", async () => {
    const files = { "Taskfile.yml": `${HEAD}includes:\n  t: ./t.yml\n\ntasks:\n  a: x\n`, "t.yml": `${HEAD}tasks:\n  b: y\n` };
    const changing = (...names: string[]): Fixer => async (_root, project, file) => project.read(file).replace(/^  (\w): (\w)$/mu, names.includes(file) ? "  $1: $2 --jinak" : "  $1: { cmd: $2 }");
    expect(Object.keys(await fixAll(files, changing()))).toEqual(["Taskfile.yml", "t.yml"]);
    expect(Object.keys(await fixAll(files, changing("t.yml")))).toEqual(["Taskfile.yml"]);
    expect(await fixAll(files, changing("Taskfile.yml", "t.yml"))).toEqual({});
  });
});

describe("hotová pravidla v našem nastavení", () => {
  const base: Files = { "README.md": "# X\n", "Taskfile.yml": `${HEAD}tasks:\n  a: x\n`, "Cargo.toml": '[package]\nname = "X"\n', "docs/a b.md": "# Cíl\n" };
  const rules = async (file: string, code: string): Promise<string[]> => {
    const files = { ...base, [file]: code };
    return [...new Set((await lintFile(create(files), makeProject(files), file)).messages.map(({ ruleId, message }) => ruleId ?? message))].filter((rule) => !rule.startsWith("project/"));
  };
  test.each([
    ["Taskfile.yml", `${HEAD}tasks:\n  a:\n    cwd: src\n    cmd: x\n`, ["schema/no-invalid"]],
    ["Taskfile.yml", `${HEAD}tasks:\n  a:\n    cmd: x\n    desc: y\n`, ["yml/sort-keys"]],
    ["Taskfile.yml", `${HEAD}tasks:\n  a:\n    vars: {}\n    desc: y\n    cmd: x\n`, ["yml/sort-keys"]],
    ["Taskfile.yml", `${HEAD}tasks:\n  a:\n    dir: x\n    env: {}\n    cmd: y\n`, []],
    ["Taskfile.yml", `tasks:\n  a: x\n\nversion: '3'\n`, ["yml/sort-keys"]],
    ["Taskfile.yml", `${HEAD}tasks:\n  a: x\n\n\n  b: y\n`, ["yml/no-multiple-empty-lines"]],
    ["Taskfile.yml", `${HEAD}tasks:\n    a: x\n`, ["yml/indent"]],
    ["Taskfile.yml", `${HEAD}tasks:\n  a: ${"x".repeat(115)}\n`, []],
    ["Taskfile.yml", `${HEAD}tasks:\n  a: ${"x".repeat(116)}\n`, ["yml/max-len"]],
    ["Taskfile.yml", `${HEAD}tasks:\n${"  a: x\n".replace("a", "b")}${"\n  # x".repeat(120)}\n`, ["max-lines"]],
    ["README.md", "# X\n\n[a](<docs/a b.md>) [b](docs/a%20b.md#cíl) [c](docs/)\n", []],
    ["README.md", "# X\n\n[a](docs/gone.md)\n", ["links/no-missing-path"]],
    ["README.md", "# X\n\n[a](<docs/a b.md#nic>)\n", ["links/no-missing-path"]],
    ["README.md", "# X\n\n[a](#nic)\n", ["links/no-missing-fragments"]],
    ["README.md", "# X\n\n# Y\n", ["markdown/no-multiple-h1"]],
    ["README.md", `# X\n\n${"x".repeat(120)}\n`, []],
    ["README.md", `# X\n\n| ${"x".repeat(120)} |\n| --- |\n`, ["md-style/max-len"]],
    ["README.md", `# X\n\n- [a](https://a.cz) ${"x ".repeat(60)}y\n`, ["md-style/max-len"]],
  ])("%s: %j", async (file, code, expected) => expect(await rules(file, code)).toEqual(expected));

  test("YAML, který nejde přečíst", async () => expect((await rules("Taskfile.yml", `${HEAD}tasks: [`))[0]).toContain("Parsing error"));

  test("formát CLAUDE.md se opraví", async () => {
    const files = { ...base, "CLAUDE.md": "Důvod.\n* a @README.md   \n* b @Taskfile.yml\n\n\n" };
    expect((await lintFile(create(files), makeProject(files), "CLAUDE.md", {}, true)).text).toBe("Důvod.\n\n- a @README.md\n- b @Taskfile.yml\n");
  });
});

const CLEAN: Files = {
  "Cargo.toml": '[workspace]\nmembers = ["crates/store"]\nresolver = "2"\n\n[workspace.metadata]\nname = "Shop"\n',
  "crates/store/Cargo.toml": '[package]\nname = "store"\nversion = "0.1.0"\nedition = "2021"\n',
  "crates/store/src/lib.rs": "",
  "sidecar/mail/main.ts": "",
  "sidecar/mail/README.md": "# Mail\n\nPosílá potvrzení objednávky.\n",
  "sidecar/mail/Taskfile.yml": "version: '3'\n\ntasks:\n  default:\n    desc: Spustí sidecar\n    summary: Zkouška odeslání bez aplikace.\n    cmd: bun main.ts\n",
  "CLAUDE.md": "Objednávky se ztrácely v e-mailech. Shop je drží na jednom místě.\n\n- technologie, struktura a mapa dokumentů @README.md\n- spustitelné úlohy @Taskfile.yml\n",
  "README.md": "# Shop\n\nServer v Rustu a sidecar v TypeScriptu.\n\n## Struktura\n\n- `crates/store/` ukládá objednávky: [jak](docs/store.md).\n- `sidecar/mail/` posílá e-maily: [popis](sidecar/mail/README.md).\n",
  "docs/store.md": "# Objednávky\n\nUkládají se celé, viz [chyby](errors.md). Testy pouští `test:unit`.\n",
  "docs/errors.md": "# Chyby\n",
  ".claude/rules/store.md": '---\npaths: "crates/store/**"\n---\n\n- Objednávku nikdy neukládej po částech.\n',
  ".claude/rules/work.md": '---\npaths: "**/*"\n---\n\n- Chybu nejdřív potvrď testem.\n',
  "Taskfile.yml": "version: '3'\n\nincludes:\n  test: ./taskfiles/test.yml\n  mail:\n    taskfile: ./sidecar/mail\n    dir: ./sidecar/mail\n\nvars:\n  PROFILE: dev\n\ntasks:\n  default:\n    desc: Vypíše úlohy\n    summary: Rozcestník bez argumentů.\n    cmd: task --list\n\n  build:\n    desc: Přeloží server\n    summary: Překlad bez spuštění.\n    cmd: cargo build --package store --profile {{.PROFILE}}\n",
  "taskfiles/test.yml": "version: '3'\n\ntasks:\n  default:\n    desc: Spustí všechny testy\n    summary: Kontrola před předáním práce.\n    cmd: { task: unit }\n\n  unit:\n    desc: Spustí testy serveru\n    summary: Rychlá zkouška změny.\n    cmd: cargo test --package store\n",
};

describe("celý skript", () => {
  const script = join(import.meta.dir, "project-lint.ts");
  const start = (root: string, ...args: string[]): { status: number | null; stdout: string } => spawnSync(process.execPath, [script, ...args], { cwd: root, encoding: "utf8" });

  test("čistý projekt projde bez nálezu a --fix v něm nic nezmění", () => {
    const root = create(CLEAN);
    for (const args of [[], ["--fix"]]) {
      const { status, stdout } = start(root, ...args);
      expect(stdout).toContain("Chyby: 0. Varování: 0.");
      expect(stdout).toContain("- .claude/rules/work.md: 30");
      expect(status).toBe(0);
    }
    expect(Object.keys(CLEAN).map((name) => readFileSync(join(root, name), "utf8"))).toEqual(Object.values(CLEAN));
  });

  test("bez --fix jen hlásí, s ním opraví a vypíše smazané komentáře", () => {
    const messy = `${CLEAN["taskfiles/test.yml"]}\n  # Mrtvá.\n  dead: { internal: true, cmd: x }\n`.replace("    cmd: cargo test --package store", "    vars: { LOST: 1 }\n    cmds: [cargo test --package store]");
    const root = create({ ...CLEAN, "taskfiles/test.yml": messy });
    const read = (): string => readFileSync(join(root, "taskfiles/test.yml"), "utf8");
    const before = start(root);
    for (const rule of ["task-comment", "task-unused", "task-var-unused", "task-cmd"]) expect(before.stdout).toContain(`- CHYBA ${rule},`);
    expect([before.status, read()]).toEqual([1, messy]);
    const after = start(root, "--fix");
    expect(after.stdout).toContain("## taskfiles/test.yml (řádky: 16 → 12, limit 300)");
    expect(after.stdout).toContain("\n- `dead: { internal: true, cmd: x }`: Mrtvá.\n");
    expect([after.status, read()]).toEqual([0, CLEAN["taskfiles/test.yml"] ?? ""]);
  });

  test("výpis: víc než 5 stejných nálezů se sbalí, pravidlo je vysvětlené jednou, chybějící soubor je chyba", () => {
    const { "CLAUDE.md": _, ...files } = CLEAN;
    const { status, stdout } = start(create({ ...files, "docs/store.md": `[a](errors.md)\n${"\n`gone.rs`\n".repeat(8)}` }));
    expect(stdout.match(/^- VAROVÁNÍ ref-backtick, /gmu)).toHaveLength(5);
    expect(stdout).toContain("- ref-backtick: a dalších 3\n");
    expect(stdout.match(/^- ref-backtick: Cesta/gmu)).toHaveLength(1);
    expect(stdout).toContain("- CHYBA missing-file, řádek 1: CLAUDE.md");
    expect(status).toBe(1);
  });

  test("argumenty", () => {
    const root = create({});
    expect([start(root), start(root, "--exit-zero"), start(root, "--nic")].map(({ status }) => status)).toEqual([1, 0, 2]);
  });

  test("ve worktree čte jen ten worktree", () => {
    const main = create({ "CLAUDE.md": "a\n", ".claude/worktrees/work/src/x.ts": "", ".claude/worktrees/work/CLAUDE.md": "b\n" });
    const tree = join(main, ".claude/worktrees/work");
    spawnSync("git", ["init", "--quiet", tree], { env: { PATH: process.env.PATH ?? "" } });
    expect(findRoot(join(tree, "src"))).toBe(tree);
    expect(loadProject(tree).read("CLAUDE.md")).toBe("b\n");
  });
});

test("které soubory se kontrolují", () => {
  const names = ["CHANGELOG.md", "CLAUDE.md", "CONTRIBUTING.md", ".claude/rules/api/users.md", ".claude/skills/a/SKILL.md", ".claude/skills/a/more/b.md", ".github/fix.md", "docs/a/b.md", "sidecar/x/README.md", "crates/y/README.md", "crates/y/CLAUDE.md", "sidecar/x/Taskfile.yml", "taskfiles/test.yml"];
  const files = { ...Object.fromEntries(names.map((name) => [name, ""])), "Taskfile.yml": `${HEAD}includes:\n  test: ./taskfiles/test.yml\n  x: ./sidecar/x\n` };
  const found = projectFiles(makeProject(files));
  expect(found).toEqual(["CLAUDE.md", "README.md", ".claude/rules/api/users.md", ".claude/skills/a/SKILL.md", ".claude/skills/a/more/b.md", "Taskfile.yml", "taskfiles/test.yml", "sidecar/x/Taskfile.yml", ".github/fix.md", "CONTRIBUTING.md", "docs/a/b.md", "sidecar/x/README.md"]);
  const text = checklists(["CLAUDE.md", "taskfiles/test.yml"]);
  expect(text).toContain("## Kontrolní seznam: CLAUDE.md");
  expect(text).toContain("Platí pro: `taskfiles/test.yml`");
  expect(text).not.toContain("## Kontrolní seznam: README.md");
});
