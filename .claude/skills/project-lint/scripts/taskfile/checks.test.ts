import { describe, expect, test } from "bun:test";
import { commandKeys } from "./checks.ts";
import { hasTask } from "./graph.ts";
import { loadTasks } from "./parse.ts";
import { testRule, type Case, type Files } from "../testing.ts";

const HEAD = "version: '3'\n\n";
const tasks = (body: string, top = ""): string => `${HEAD}${top ? `${top}\n\n` : ""}tasks:\n${body}\n`;
const on = (file: string, base: Files = {}) => (name: string, cases: Record<string, Case>): void => testRule(name, file, base, cases);
const main = on("Taskfile.yml");
const cmd = (text: string, more = ""): string => tasks(`  a:\n${more}    cmds: [${JSON.stringify(text)}, y]`);
const each = (codes: string[], errors?: number, wrap = (code: string): string => cmd(code)): Record<string, Case> =>
  Object.fromEntries(codes.map((code) => [code, { code: wrap(code), ...(errors === undefined ? {} : { errors }) }]));

const SCHEMA = "# yaml-language-server: $schema=https://taskfile.dev/schema.json\n";
main("task-comment", {
  "schéma na prvním řádku, mřížka v textu a v shellu": { code: `${SCHEMA}${tasks("  a: 'x # y'\n\n  b: echo a#b\n\n  c: |\n    # v shellu\n    x")}` },
  "schéma jinde": { code: `\n${SCHEMA}${tasks("  a: x")}`, errors: 1, output: `\n${tasks("  a: x")}` },
  "vlastní řádek": { code: tasks("  # Popis.\n  a: x"), errors: ["Popis."], output: tasks("  a: x") },
  "za hodnotou": { code: tasks("  a: x # proč"), errors: ["proč"], output: tasks("  a: x") },
});
main("task-shell-comment", { shebang: { code: cmd("#!/bin/sh\nx") }, komentář: { code: cmd("# proč\nx"), errors: 1 } });
main("task-default", { první: { code: tasks("  default: x\n\n  a: y") }, jiná: { code: tasks("  a: x"), errors: ["první je a"] } });

const INTERNAL = "internal: true, cmd: y";
main("task-internal", {
  veřejná: { code: tasks("  a: { desc: x, summary: y, cmd: z }") },
  "interní se summary": { code: tasks(`  a: { summary: x, ${INTERNAL} }`) },
  "interní bez popisu": { code: tasks(`  a: { ${INTERNAL} }`) },
  "interní s desc": { code: tasks(`  a: { desc: x, ${INTERNAL} }`), errors: 1 },
  "veřejná bez summary": { code: tasks("  a: { desc: x, cmd: z }"), errors: 1 },
  "zkrácený zápis": { code: tasks("  a: x\n\n  b: [x, y]"), errors: 2 },
});
main("task-desc", {
  "50 znaků": { code: tasks(`  a: { desc: ${"ž".repeat(50)}, summary: y, cmd: z }`) },
  "51 znaků": { code: tasks(`  a: { desc: ${"ž".repeat(51)}, summary: y, cmd: z }`), errors: 1 },
  chybí: { code: tasks("  a: { summary: y, cmd: z }"), errors: 1 },
  interní: { code: tasks(`  a: { summary: x, ${INTERNAL} }`) },
});
const summary = (...lines: string[]): string => tasks(`  a:\n    summary: |\n${lines.map((line) => (line === "" ? "" : `      ${line}`)).join("\n")}\n    cmd: x`);
main("task-summary", {
  "2 řádky po 100 znacích": { code: summary("x".repeat(100), "y".repeat(100)) },
  "3 řádky": { code: summary("a", "b", "c"), errors: 1 },
  "101 znaků": { code: summary("x".repeat(101)), errors: 1 },
  "prázdný řádek": { code: summary("a", "", "b"), errors: 1 },
});
main("task-order", {
  správně: { code: tasks(`  a: x\n\n  b: { ${INTERNAL} }`) },
  "interní uprostřed": { code: tasks(`  b: { ${INTERNAL} }\n\n  a:\n    cmd: |\n      x\n\n  c: z`), errors: ["a je za b", "c je za b"], output: tasks(`  a:\n    cmd: |\n      x\n\n  c: z\n\n  b: { ${INTERNAL} }`) },
  "s komentářem se nepřesouvá": { code: tasks(`  b: { ${INTERNAL} }\n\n  # c\n  a: x`), errors: 1 },
});
main("task-gap", {
  správně: { code: `silent: true\nrun: once\n\n${tasks("  a: x\n\n  b: y")}` },
  "mezi úlohami": { code: tasks("  a: |\n    x\n  b: y"), errors: 1, output: tasks("  a: |\n    x\n\n  b: y") },
  "uvnitř úlohy": { code: tasks("  a:\n    desc: |\n      x\n\n      y\n\n    cmd: z"), errors: ["a: prázdný řádek nad `cmd`"], output: tasks("  a:\n    desc: |\n      x\n\n      y\n    cmd: z") },
  "mezi sekcemi": { code: "version: '3'\ntasks:\n  a: x\n", errors: 1, output: tasks("  a: x").trimEnd() + "\n" },
});
main("task-template", {
  správně: { code: tasks("  a: 'x {{.X}} {{- .X -}} {{if .X}}1{{end}}'\n\n  # {{ .X }}\n  b: y") },
  mezery: { code: tasks("  a: x {{ .X }}"), errors: 2, output: tasks("  a: x {{.X}}") },
});
main("task-cmd", {
  "2 příkazy": { code: tasks("  a: { cmds: [x, y] }\n\n  b: [x]") },
  prázdné: { code: tasks("  a: { cmds: [] }"), errors: ["a: 0"] },
  "na 1 řádku": { code: tasks("  a:\n    cmds: [x --y]"), errors: 1, output: tasks("  a:\n    cmd: x --y") },
  text: { code: tasks("  a:\n    cmds:\n      - 'x: y'"), errors: 1, output: tasks("  a:\n    cmd: 'x: y'") },
  "víceřádkový text": { code: tasks("  a:\n    cmds:\n      - |\n        x\n          y\n\n        z\n    silent: true"), errors: 1, output: tasks("  a:\n    cmd: |\n        x\n          y\n\n        z\n    silent: true") },
  volání: { code: tasks("  a:\n    cmds:\n      - task: b\n        vars:\n          X: 1"), errors: 1, output: tasks("  a:\n    cmd:\n      task: b\n      vars:\n        X: 1") },
});

main("task-unused", {
  "volaná šablonou": { code: tasks(`  a: { cmd: { task: 'b-{{OS}}' } }\n\n  b-x: { ${INTERNAL} }`) },
  "i ta, kterou volá jen nepoužitá": {
    code: tasks("  a: x\n\n  b:\n    internal: true\n    cmd: { task: c }\n\n  d: z\n\n  c:\n    internal: true\n    cmd: y"),
    errors: ["b", "c"],
    output: tasks("  a: x\n\n  d: z"),
  },
  "nečitelný include": { code: tasks(`  a: { ${INTERNAL} }`, "includes:\n  gone: ./gone.yml") },
});
main("task-var-unused", {
  ...each(["x {{.X}}", "{{if eq .X 1}}x{{end}}", '{{index . "X"}}', "{{spew .}}"], undefined, (code) => tasks(`  a: ${JSON.stringify(code)}`, "vars:\n  X: 1")),
  globální: { code: tasks("  a: x {{.Y}}", "vars:\n  X: 1\n  Y: 2"), errors: ["X"], output: tasks("  a: x {{.Y}}", "vars:\n  Y: 2") },
  poslední: { code: tasks("  a:\n    vars:\n      X: 1\n    cmd: x"), errors: ["X"], output: tasks("  a:\n    cmd: x") },
  "uvnitř závorek": { code: tasks("  a:\n    vars: { X: 1, Y: 2, Z: 3 }\n    cmd: x {{.X}} {{.Z}}"), errors: ["Y"], output: tasks("  a:\n    vars: { X: 1, Z: 3 }\n    cmd: x {{.X}} {{.Z}}") },
  "čte ji jen nečtená nebo sama sebe": { code: tasks("  a: x", "vars:\n  X: 1\n  Y: '{{.X}}'\n  Z: '{{.Z | default 1}}'"), errors: ["X", "Y", "Z"], output: tasks("  a: x", "vars:\n  Y: '{{.X}}'") },
  "tečka v range je jen položka": { code: tasks('  a: \'{{range .L}}{{printf "%s" .}}{{end}}\'', "vars:\n  L: [1]\n  X: 1"), errors: ["X"], output: tasks('  a: \'{{range .L}}{{printf "%s" .}}{{end}}\'', "vars:\n  L: [1]") },
  "requires, for a ref": { code: tasks("  a:\n    requires: { vars: [{ name: X, enum: { ref: .Y } }] }\n    cmds: [y, { for: { var: Z }, cmd: 'x {{.ITEM}}' }]", "vars:\n  X: 1\n  Y: [1]\n  Z: a b") },
  "jiný soubor": { code: tasks("  a: x", "includes:\n  t: ./t.yml\n\nvars:\n  X: 1"), files: { "t.yml": tasks("  b: y {{.X}}") } },
});

main("task-shell", {
  ...each(["cd app && bun test", "source .env && x", "task build", "$TASK_EXE build", "set -euo pipefail\nx", "read -p 'Ok?' ok", "trap 'x' EXIT", "for f in a b; do echo $f; done", "a & b & wait", "x || true", "command -v docker || exit 1", "[ $(uname) = Darwin ] && x", "[ -z \"$X\" ] && echo chybí && exit 1"], 1),
  ...each(["task --list", "echo {{if .X}}a{{end}}", "echo cd app", "bun run build 2>&1", "a && b", "docker compose up -d", "x --set -e", "curl 'http://x/?a=1&b=2'"]),
  "podmínky nejsou příkazy": { code: cmd("x", "    if: '[ \"$CI\" = true ]'\n    preconditions: [{ sh: command -v x || exit 1, msg: y }]\n") },
});
main("task-shell-logic", {
  ...each(["export A=1; x", "if [ a = b ]; then x; fi", "[ -f out ] || x", "timeout 5 x", "echo ${X:-1}", "x \"$@\"", "jq -r .version package.json", "ls | xargs -n1 -P4 x"], 1),
  "stejné prostředí": { code: tasks("  a: [CI=1 x, CI=1 y]"), errors: ["a: `CI=1` 2× → `env:`"] },
});
main("task-long-block", { "5 řádků": { code: cmd("a\nb\nc\nd\ne") }, "6 řádků": { code: cmd("a\nb\nc\nd\ne\nf"), errors: 1 } });
main("task-precondition", { ...each(["[{ sh: x, msg: y }]"], undefined, (code) => cmd("x", `    preconditions: ${code}\n`)), ...each(["[x]", "[{ sh: x }]", "&kotva [x]"], 1, (code) => cmd("x", `    preconditions: ${code}\n`)) });
main("task-repeat", { "ve 2 úlohách": { code: tasks("  a: x $(date)\n\n  b: y $(date)"), errors: ["$(date) 2× v a, b"] }, jednou: { code: tasks("  a: x $(date)") } });
main("task-duplicate", { stejné: { code: tasks("  a: bun test a b\n\n  b: CI=1 bun test a c"), errors: ["`bun test a` 2× v a, b"] }, jiné: { code: tasks("  a: bun test a\n\n  b: bun test b") } });
main("task-name", { ...each(["build:web", "a-b", "'build:*'"], undefined, (code) => tasks(`  ${code}: x`)), ...each(["do_it", "Build"], 1, (code) => tasks(`  ${code}: x`)) });
main("task-var-name", { správně: { code: tasks("  a: x", "vars:\n  PORT_2: 1") }, malými: { code: tasks("  a: { vars: { x: 1 }, cmd: y }", "vars:\n  port: 1"), errors: 2 } });

main("task-ref", {
  ...each(["deps: [nic]", "cmd: { task: nic }", "deps: [':nic']"], 1, (code) => tasks(`  a: { ${code} }`)),
  existující: { code: tasks("  a: { deps: ['c:d', '{{.X}}', b, build:web] }\n\n  b: x\n\n  'build:*': y", "includes:\n  c: ./c.yml"), files: { "c.yml": tasks("  d: x") } },
});
main("task-var-shadow", {
  konstanta: { code: tasks("  a: { cmd: { task: b, vars: { X: 1 } } }\n\n  b: { vars: { X: 2 }, cmd: y }"), errors: ["b: X, předává ji a"] },
  "výchozí hodnota": { code: tasks("  a: { cmd: { task: b, vars: { X: 1 } } }\n\n  b: { vars: { X: '{{.X | default 2}}' }, cmd: y }") },
  "podle popisu": { code: tasks("  a: { desc: Spustí (PORT=4000), vars: { PORT: 3000 }, cmd: y }"), errors: 1 },
});
main("task-var-shell", {
  "vars v shellu": { code: cmd("echo $X", "    vars: { X: a }\n"), errors: ["a: `$X` je z `vars`"] },
  "env v šabloně": { code: cmd("echo {{.X}}", "    env: { X: a }\n"), errors: ["a: `{{.X}}` je z `env` úlohy"] },
  správně: { code: cmd("echo $X {{.Y}}", "    env: { X: a }\n    vars: { Y: b }\n") },
});
main("task-list-ref", { šablona: { code: tasks("  a: { cmd: { task: b, vars: { L: '{{.LIST}}' } } }\n\n  b: x", "vars:\n  LIST: [a, b]"), errors: 1 }, ref: { code: tasks("  a: { cmd: { task: b, vars: { L: { ref: .LIST } } } }\n\n  b: x", "vars:\n  LIST: [a, b]") } });
main("task-label", { bez: { code: tasks("  a: { cmd: { task: b, vars: { L: a } } }\n\n  b: { sources: [x], cmd: y }"), errors: ["b"] }, s: { code: tasks("  a: { cmd: { task: b, vars: { L: a } } }\n\n  b: { sources: [x], label: 'b-{{.L}}', cmd: y }") } });
const shared = (run: string): string => tasks(`  i: { ${run}cmd: x }\n\n  a: { deps: [i], cmd: a }\n\n  b: { deps: [i], cmd: b }\n\n  all: { deps: [a, b] }`);
main("task-run-once", { bez: { code: shared(""), errors: ["i"] }, s: { code: shared("run: once, ") } });
main("task-twins", { dvojčata: { code: tasks("  dev-a: { dir: apps/a, cmd: bun dev }\n\n  dev-b: { dir: apps/b, cmd: bun dev }"), errors: 1 }, "krátké úlohy": { code: tasks("  a: x --a\n\n  b: x --b") } });
main("task-global-sh", { menšina: { code: tasks("  a: x {{.SHA}}\n\n  b: y\n\n  c: z", "vars:\n  SHA: { sh: git rev-parse HEAD }"), errors: 1 }, většina: { code: tasks("  a: x {{.SHA}}\n\n  b: y {{.SHA}}", "vars:\n  SHA: { sh: git rev-parse HEAD }") } });
main("task-secret", {
  "hodnota v souboru": { code: cmd("x", "    env: { API_TOKEN: abc123 }\n"), errors: 1 },
  "sh bez secret": { code: cmd("x", "    vars: { API_TOKEN: { sh: vault read x } }\n"), errors: 1 },
  správně: { code: cmd("x", "    vars: { API_TOKEN: { sh: vault read x, secret: true } }\n    env: { TOKEN: '{{.API_TOKEN}}' }\n") },
});
main("task-include", {
  "vzdálený, chybějící a nevložený": {
    code: tasks("  a: x", "includes:\n  gone: ./gone.yml\n  maybe: { taskfile: ./maybe.yml, optional: true }\n  far: https://example.com/Taskfile.yml"),
    files: { "taskfiles/lost.yml": "" },
    errors: ["taskfiles/lost.yml není v `includes`", "gone: ./gone.yml neexistuje", "far: https://example.com/Taskfile.yml bez `checksum`"],
  },
});

const PROJECT: Files = { "Taskfile.yml": tasks("  a: x", "includes:\n  test: ./taskfiles/test.yml\n  side:\n    taskfile: ./sidecar\n    dir: ./sidecar"), "taskfiles/test.yml": tasks("  a: x"), "sidecar/Taskfile.yml": tasks("  a: x"), "sidecar/tools/a.ts": "", "tools/b.sh": "" };
const included = on("taskfiles/test.yml", PROJECT);
included("task-dotenv", { dotenv: { code: `${HEAD}dotenv: ['.env']\n\ntasks:\n  a: x\n`, errors: 1 } });
included("task-ref", { kořenová: { code: tasks("  b: { deps: [':side:a', ':a', b] }") }, cizí: { code: tasks("  b: { deps: [':gone', gone] }"), errors: 2 } });
included("task-dead-path", { ...each(["sh tools/b.sh", "bun var/made.ts", "sh {{.ROOT_DIR}}/tools/gone.sh"]), ...each(["x && CI=1 ./tools/gone.sh"], 1) });
on("sidecar/Taskfile.yml", PROJECT)("task-dead-path", { ...each(["bun tools/a.ts"]), ...each(["sh tools/b.sh"], 1), "jiná složka": { code: cmd("sh tools/b.sh", "    dir: ..\n") } });

test("názvy úloh ze všech souborů", () => {
  const files: Files = { "Taskfile.yml": tasks("  run: x", "includes:\n  side:car: { taskfile: ./sidecar, aliases: [sc] }\n  flat: { taskfile: ./flat.yml, flatten: true }"), "sidecar/Taskfile.yml": tasks("  default: x\n\n  'part:*': x"), "flat.yml": tasks("  loose: x") };
  const all = loadTasks((path) => files[path] ?? null);
  expect([...all.names].sort()).toEqual(["loose", "run", "sc", "sc:default", "sc:part:*", "side:car", "side:car:default", "side:car:part:*"]);
  expect(["sc:part:2", "sc:*", "loose", "gone", "gone:*", "part:2"].map((name) => hasTask(all, name))).toEqual([true, true, true, false, false, false]);
});

describe("části příkazu", () => {
  test.each([
    ["CI=1 bun test a b c", ["bun test a"]],
    ["bun a && echo x; bun b | tee c", ["bun a", "bun b |"]],
    ["git commit -m 'a && b'", ["git commit -m"]],
    ["if [ a ]; then\n  cp a b\nfi", ["cp a b"]],
  ])("%s", (text, expected) => expect(commandKeys(text)).toEqual(expected));
});
