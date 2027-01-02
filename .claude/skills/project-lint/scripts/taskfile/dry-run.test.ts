import { describe, expect, setDefaultTimeout, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { cargoProblems } from "./cargo.ts";
import { dryRun, readCommands, type DryResult } from "./dry-run.ts";
import { loadProject } from "../project/project.ts";

// Testy pouštějí celý skript nebo Task, na vytíženém stroji nestačí výchozích 5 s.
setDefaultTimeout(60_000);

/** Založí projekt na disku, vyzkouší ho a vrátí i seznam souborů po zkoušce. */
async function tryOut(files: Record<string, string>): Promise<DryResult & { after: string[] }> {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "project-lint-test-")));
  try {
    for (const [name, text] of Object.entries(files)) {
      mkdirSync(dirname(join(root, name)), { recursive: true });
      writeFileSync(join(root, name), text);
    }
    spawnSync("git", ["init", "--quiet", root], { env: { PATH: process.env.PATH ?? "" } });
    const result = await dryRun(root, loadProject(root));
    return { ...result, after: readdirSync(root).filter((name) => name !== ".git").sort() };
  } finally {
    rmSync(root, { recursive: true });
  }
}

const file = (tasks: string, top = ""): string => `version: '3'\n${top}\ntasks:\n${tasks}\n`;
const rules = async (tasks: string, top = ""): Promise<string[]> => (await tryOut({ "Taskfile.yml": file(tasks, top) })).findings.map(({ rule, excerpt }) => `${rule} ${excerpt}`);

test("nic se nespustí a v projektu nic nepřibude", async () => {
  const { after, findings, skipped, checked } = await tryOut({
    "Taskfile.yml": file(
      `  a:
    dir: made-dir
    vars: { X: { sh: touch ran-task-var } }
    env: { Y: { sh: touch ran-task-env } }
    status: [touch ran-status; false]
    preconditions: [{ sh: touch ran-precondition, msg: x }, touch ran-precondition-2]
    if: touch ran-if
    prompt: Opravdu?
    sources: [Taskfile.yml]
    generates: [out]
    deps: [{ task: b, vars: { Z: { sh: touch ran-call-var } } }]
    cmds:
      - defer: touch ran-defer
      - touch ran-cmd {{.X}}
      - { cmd: touch ran-cond, if: touch ran-cmd-if }
      - echo x > ran-redirect

  b: { dir: 'made-{{.G}}', cmd: touch ran-dep }`,
      "vars: { G: { sh: touch ran-global } }\nenv: { E: { sh: touch ran-global-env } }\n",
    ),
  });
  expect({ after, findings, skipped, checked }).toEqual({ after: ["Taskfile.yml"], findings: [], skipped: [], checked: 2 });
});

describe("co zkouška najde", () => {
  test.each([
    ["kruh", "  a: { cmds: [x, { task: b }] }\n\n  b: { deps: [a] }", ["task-cycle a → b → a"]],
    ["kruh s run: once, na kterém se Task zasekne", "  a: { run: once, deps: [b] }\n\n  b: { run: once, deps: [a] }", ["task-cycle a → b → a"]],
    ["kruh, který může ukončit podmínka", "  a: { cmds: [x, { task: b, if: 'false' }] }\n\n  b: { cmds: [y, { task: a }] }", []],
    ["překlep v proměnné", "  a: 'x {{.IMGAE}}'", ["task-undefined .IMGAE"]],
    ["nastavené a nepovinné proměnné", "  a: { vars: { V: 1 }, cmds: ['x {{.V}} {{.G}} {{.NIC | default \"y\"}}', 'z {{.CLI_ARGS}}{{if .JINA}}a{{end}}'] }", []],
    ["neznámá funkce", "  a: 'x {{nic \"a\"}}'", ['task-dry a: template: :1: function "nic" not defined']],
    ["chybějící vstup volané úlohy", "  a: { cmds: [x, { task: b }] }\n\n  b: { requires: { vars: [NAME] }, cmd: 'y {{.NAME}}' }", ['task-dry a: Task "b" cancelled because it is missing required variables: NAME']],
    ["předaný vstup a výčet", "  a: { cmds: [x, { task: b, vars: { NAME: z } }] }\n\n  b: { requires: { vars: [{ name: NAME, enum: [z] }] }, cmd: 'y {{.NAME}}' }", []],
    ["složené jméno úlohy, která není", "  a: { vars: { K: c }, cmds: [x, { task: 'b-{{.K}}' }] }", ['task-dry a: Task "b-c" does not exist']],
    ["neukončená uvozovka", "  a: 'echo \"x'", ['task-syntax a: 1:6: reached EOF without closing quote `"`, `echo "x`']],
    ["chyba v status", "  a: { status: ['if x; then y'], cmd: y }", ["task-syntax a: 1:1: `if` statement must end with `fi`, `if x; then y`"]],
    ["neznámá funkce v dir", "  a: { dir: '{{nic 1}}', cmd: y }", ['task-dry a: template: :2: function "nic" not defined']],
    ["stejný příkaz dvakrát v 1 běhu", "  a: { deps: [b, c] }\n\n  b: { deps: [i], cmd: y }\n\n  c: { deps: [i], cmd: z }\n\n  i: bun install", ["task-rerun a: 2× [i] bun install"]],
    ["příprava s run: once", "  a: { deps: [b, c] }\n\n  b: { deps: [i], cmd: y }\n\n  c: { deps: [i], cmd: z }\n\n  i: { run: once, cmd: bun install }", []],
    ["stejný příkaz ve 2 úlohách", "  a: bun test {{.G}}\n\n  b: bun test 7", ["task-same b, a: bun test 7"]],
    ["stejný příkaz s jiným prostředím nebo argumenty", "  a: bun test 7\n\n  b: { env: { E: 1 }, cmd: bun test 7 }\n\n  c: 'bun test 7 {{.CLI_ARGS}}'", []],
    ["zástupný název a víceřádkový příkaz", "  'a:*': { vars: { N: '{{index .MATCH 0}}' }, cmd: \"cat <<X\\n{{.N}}\\nX\\n\" }", []],
    ["dvojité závorky ve výsledku", "  a: \"docker ps --format '{{\\\"{{\\\"}}.ID}}'\"", []],
  ])("%s", async (_, tasks, expected) => {
    expect(await rules(tasks, "vars: { G: 7 }\n")).toEqual(expected);
  });
});

test("výsledek, který závisí na skutečné hodnotě, není chyba", async () => {
  const { findings, skipped } = await tryOut({ "Taskfile.yml": file("  a:\n    vars:\n      RAW: { sh: cat x.json }\n      PKG: { ref: fromJson .RAW }\n    cmd: x {{.PKG.name}}") });
  expect(findings).toEqual([]);
  expect(skipped).toEqual([expect.stringContaining("a (template:")]);
});

test("víc souborů: nález je u svého Taskfile a dir se počítá od něj", async () => {
  const { findings, checked, after } = await tryOut({
    "Taskfile.yml": file("  a: { cmd: { task: 'side:car:b' } }", "includes:\n  side:car:\n    taskfile: ./sidecar\n    dir: ./sidecar\n  gone: ./gone.yml\n"),
    "sidecar/Taskfile.yml": file("  b:\n    sources: ['src/*.ts']\n    cmds:\n      - for: sources\n        cmd: bun {{.ITEM}}\n      - x {{.PREKLEP}}\n\n  c: { internal: true, cmd: y }"),
    "sidecar/src/m.ts": "",
  });
  expect(findings.map((finding) => [finding.rule, finding.file, finding.line])).toEqual([["task-undefined", "sidecar/Taskfile.yml", 9]]);
  expect([checked, after]).toEqual([2, ["Taskfile.yml", "sidecar"]]);
});

test("cargo: crate, příklad a profil podle skutečného workspace", async () => {
  const { findings } = await tryOut({
    "Cargo.toml": '[workspace]\nmembers = ["one"]\nresolver = "2"\n\n[profile.fast]\ninherits = "dev"\n',
    "one/Cargo.toml": '[package]\nname = "one"\nversion = "0.1.0"\nedition = "2021"\n',
    "one/src/lib.rs": "",
    "one/examples/demo.rs": "fn main() {}\n",
    "Taskfile.yml": file("  ok: cargo run --profile fast --package one --example demo -- --package x\n\n  bad: cargo test -p two --example gone --profile slow"),
  });
  expect(findings.map(({ excerpt }) => excerpt).sort()).toEqual(["bad: crate two", "bad: example gone", "bad: profil slow"]);
});

test("cargo: kde příznak znamená něco jiného, se nic nehlásí", () => {
  const workspace = { packages: new Set(["one"]), targets: { bin: new Set<string>(), example: new Set<string>(), test: new Set<string>(), bench: new Set<string>() }, profiles: new Set(["dev"]) };
  const problems = (text: string): string[] => cargoProblems(text, workspace);
  expect(["cargo nextest run --profile ci -p one", "cargo fmt --manifest-path x/Cargo.toml --package two", "cargo test --package $X", "cargo test --package 'a*'", "echo --package two", "cargo mkdir -p two"].flatMap(problems)).toEqual([]);
  expect(problems("x && RUST_LOG=1 cargo nextest run --package=two --cargo-profile slow")).toEqual(["crate two", "profil slow"]);
});

test("výpis task --dry", () => {
  expect(readCommands("task: [a] cat <<X\nb\nX\n\ntask: [c:d] # project-lint\ntest -f x\ntask: Failed to run task\n")).toEqual([
    { task: "a", text: "cat <<X\nb\nX", probe: false },
    { task: "c:d", text: "test -f x", probe: true },
  ]);
});
