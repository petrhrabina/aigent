import { describe, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { RuleTester } from "eslint";
import { configFor, RULES } from "./eslint.ts";
import { createProject, kindOf, type Project } from "./project/project.ts";

/** Společné věci pro testy. */

RuleTester.describe = describe;
RuleTester.it = test;
RuleTester.itOnly = test.only;

export type Files = Record<string, string>;

/** Projekt jen v paměti. Složky `var/` a `target/` git ignoruje. */
export const makeProject = (files: Files): Project => createProject(Object.keys(files), (path) => files[path] ?? "", (path) => /^(?:var|target)\//u.test(path));

export interface Case {
  code: string;
  /** Hlášky, nebo jen jejich počet. Bez nich nesmí pravidlo nic najít. */
  errors?: number | string[];
  output?: string;
  /** Ostatní soubory projektu. */
  files?: Files;
}

/** Pustí pravidlo přes RuleTester tak, jak je nastavené v tabulce pravidel. */
export function testRule(name: string, file: string, base: Files, cases: Record<string, Case>): void {
  const root = process.cwd();
  for (const [title, { code, errors, output, files }] of Object.entries(cases)) {
    const [config] = configFor(kindOf(file), root, makeProject({ ...base, ...files, [file]: code }));
    const local = config?.plugins?.project?.rules?.[name];
    const setting = config?.rules?.[`project/${name}`];
    if (!local || !config?.language || !(name in RULES)) throw new Error(`pravidlo ${name} pro ${file} neplatí`);
    const tester = new RuleTester({ plugins: config.plugins ?? {}, language: config.language, languageOptions: config.languageOptions ?? {} } as ConstructorParameters<typeof RuleTester>[0]);
    const shared = { name: title, code, filename: join(root, file), options: Array.isArray(setting) ? setting.slice(1) : [] };
    const expected = typeof errors === "number" ? errors : (errors?.map((message) => ({ message })) ?? []);
    tester.run(name, local as Parameters<RuleTester["run"]>[1], errors === undefined ? { valid: [shared], invalid: [] } : { valid: [], invalid: [{ ...shared, errors: expected, ...(output === undefined ? {} : { output }) }] });
  }
}

/** Založí projekt na disku v dočasné složce. */
export function createOnDisk(files: Files): string {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "project-lint-test-")));
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, name)), { recursive: true });
    writeFileSync(join(root, name), text);
  }
  spawnSync("git", ["init", "--quiet", root], { env: { PATH: process.env.PATH ?? "" } });
  return root;
}
