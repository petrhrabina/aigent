#!/usr/bin/env bun
/** Zkontroluje harness projektu: CLAUDE.md, README.md, .claude/rules, všechny Taskfile a dokumenty. */
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";

const skill = join(import.meta.dir, "..");
// Při prvním spuštění se doinstaluje ESLint s pluginy, verze jsou zamčené.
if (!existsSync(join(skill, "node_modules/eslint"))) {
  const { status, stderr } = spawnSync(process.execPath, ["install", "--frozen-lockfile"], { cwd: skill, encoding: "utf8" });
  if (status !== 0) {
    console.log(`project-lint selhal: bun install: ${stderr.trim()}`);
    process.exit(process.argv.includes("--exit-zero") ? 0 : 2);
  }
}
const { main } = await import("./cli.ts");
process.exit(await main(process.argv.slice(2)));
