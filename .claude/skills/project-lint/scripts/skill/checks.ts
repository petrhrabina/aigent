import { spawnSync } from "node:child_process";
import type { Node } from "mdast";
import type { Check } from "../markdown/checks.ts";
import { frontOf, rulePaths, type Front } from "../markdown/parse.ts";
import { expandBraces } from "../project/paths.ts";
import { exists, isLivePattern, kindOf, skillFolder, type Project } from "../project/project.ts";
import { bodyStart, injectedOf, isAllowed, splitCommand, toolsOf } from "./parse.ts";

/**
 * Pravidla pro SKILL.md, příkazy a agenty podle dokumentace Claude Code:
 * https://code.claude.com/docs/en/skills a https://code.claude.com/docs/en/sub-agents.
 *
 * Claude Code neznámý klíč ani proměnnou neohlásí, jen je nepoužije. Chybný příkaz naopak zruší celé načtení.
 */

/** Důvod, proč hodnota nesedí, nebo null. */
type Test = (value: unknown) => string | null;

const text: Test = (value) => (typeof value === "string" && value.trim() !== "" ? null : "má být neprázdný text");
const flag: Test = (value) => (/^(?:true|false|yes|no|on|off|1|0)$/iu.test(String(value)) ? null : "má být `true` nebo `false`");
const map: Test = (value) => (typeof value === "object" && value !== null && !Array.isArray(value) ? null : "má být mapa klíčů a hodnot");
const oneOf = (...values: string[]): Test => (value) => (values.includes(String(value)) ? null : `má být ${values.join(", ")}`);
const listing: Test = (value) => (typeof value === "string" || (Array.isArray(value) && value.every((item) => typeof item === "string")) ? null : "má být text nebo seznam textů");
const number: Test = (value) => (Number.isInteger(value) && Number(value) > 0 ? null : "má být kladné celé číslo");

const EFFORT = oneOf("low", "medium", "high", "xhigh", "max");
/** Zkrácený název, celé ID modelu, nebo ARN a název nasazení u jiného poskytovatele. */
const model: Test = (value) => (/^(?:(?:inherit|default|best|fable|sonnet|opus|haiku|opusplan)(?:\[1m\])?|claude-[\w.-]+(?:\[1m\])?|\S+[/:]\S+)$/u.test(String(value)) ? null : "není název modelu, použij třeba `opus` nebo `claude-opus-5-6`");
const tools: Test = (value) => {
  if (listing(value)) return listing(value);
  const all = toolsOf(value);
  if (all === null) return "nesedí závorky";
  const wrong = all.find((tool) => !/^(?:[A-Z][A-Za-z]*(?:\(.+\))?|mcp__[\w*-]+(?:\(.+\))?)$/su.test(tool));
  if (wrong !== undefined) return `\`${wrong}\` nemá tvar \`Nástroj\` nebo \`Nástroj(vzor)\``;
  return null;
};
const allowed: Test = (value) => tools(value) ?? (toolsOf(value)?.some((tool) => /^Bash(?:\(\s*\*\s*\))?$/u.test(tool)) ? "`Bash` bez vzoru povolí každý příkaz" : null);
const ARGUMENT = /^[A-Za-z_]\w*$/u;
const argumentsOf = (value: unknown): string[] => (Array.isArray(value) ? value.map(String) : String(value ?? "").split(/\s+/u)).filter(Boolean);

const EVENTS = "SessionStart Setup UserPromptSubmit UserPromptExpansion PreSkillShellCommand PreToolUse PermissionRequest PermissionDenied PostToolUse PostToolUseFailure PostToolBatch Notification MessageDisplay SubagentStart SubagentStop TaskCreated TaskCompleted Stop StopFailure Interrupt TeammateIdle InstructionsLoaded ConfigChange CwdChanged DirectoryAdded FileChanged WorktreeCreate WorktreeRemove PreCompact PostCompact PreModelSwitch PostModelSwitch Elicitation ElicitationResult SessionEnd".split(" ");
const hooks: Test = (value) => {
  const wrong = map(value) ?? Object.entries(value as Front).map(([name, all]) => (!EVENTS.includes(name) ? `událost ${name} neexistuje` : Array.isArray(all) ? null : `${name} má být seznam`)).find(Boolean);
  return wrong ?? null;
};

const SKILL_KEYS: Record<string, Test> = {
  name: (value) => text(value) ?? (/^[a-z0-9]+(?:-[a-z0-9]+)*$/u.test(String(value)) ? null : "má být malými písmeny s pomlčkami"),
  description: text,
  when_to_use: text,
  "argument-hint": (value) => (Array.isArray(value) ? "dej do uvozovek, hranaté závorky jsou v YAML seznam" : text(value)),
  arguments: (value) => listing(value) ?? (argumentsOf(value).every((name) => ARGUMENT.test(name)) ? null : "názvy mají být jen z písmen, číslic a podtržítek"),
  "disable-model-invocation": flag,
  "user-invocable": flag,
  "allowed-tools": allowed,
  "disallowed-tools": tools,
  model,
  effort: EFFORT,
  context: oneOf("fork"),
  agent: text,
  background: flag,
  hooks,
  paths: listing,
  shell: oneOf("bash", "powershell"),
  metadata: map,
  license: text,
  compatibility: (value) => text(value) ?? (String(value).length > 500 ? "má víc než 500 znaků" : null),
};
/** Příkaz v `.claude/commands/` se jmenuje podle souboru. */
const { name: _name, paths: _paths, ...COMMAND_KEYS } = SKILL_KEYS;
const AGENT_KEYS: Record<string, Test> = {
  name: (value) => text(value) ?? (/^-|:/u.test(String(value)) || String(value).length > 256 ? "nesmí začínat pomlčkou, obsahovat dvojtečku ani mít víc než 256 znaků" : null),
  description: text,
  tools: listing,
  disallowedTools: listing,
  model,
  permissionMode: oneOf("default", "acceptEdits", "auto", "dontAsk", "bypassPermissions", "plan", "manual"),
  maxTurns: number,
  autoCompactWindow: (value) => number(value) ?? (Number(value) < 100_000 ? "má být aspoň 100000" : null),
  skills: listing,
  mcpServers: (value) => (Array.isArray(value) ? null : map(value)),
  hooks,
  memory: oneOf("user", "project", "local"),
  background: flag,
  omitClaudeMd: flag,
  effort: EFFORT,
  isolation: oneOf("worktree"),
  color: oneOf("red", "blue", "green", "yellow", "purple", "orange", "pink", "cyan"),
  initialPrompt: text,
  experimental: map,
};

/** Delší popis Claude Code v seznamu skillů uřízne. */
const MAX_DESCRIPTION = 1_536;
const BUILT_IN = ["Explore", "Plan", "general-purpose"];
const SKILL = ["CLAUDE_SKILL_DIR", "CLAUDE_PROJECT_DIR", "CLAUDE_SESSION_ID", "CLAUDE_EFFORT"];

const isCommand = (file: string): boolean => file.startsWith(".claude/commands/");
const at = (line: number): Node => ({ type: "text", position: { start: { line, column: 1 }, end: { line, column: 1 } } }) as Node;
/** Řádek klíče hlavičky. */
const keyLine = (lines: string[], key: string): Node => at(Math.max(1, lines.findIndex((row) => row.startsWith(`${key}:`)) + 1));

function agentExists(name: string, project: Project): boolean {
  // Agent z pluginu má v názvu dvojtečku a v projektu být nemůže.
  if (BUILT_IN.includes(name) || name.includes(":")) return true;
  return [...project.files].some((path) => kindOf(path) === "agent" && new RegExp(`^name:\\s*["']?${RegExp.escape(name)}["']?\\s*$`, "mu").test(project.read(path)));
}

/** Je místo v textu příkazu uvnitř uvozovek? */
const isQuoted = (command: string, index: number): boolean => {
  const before = command.slice(0, index).replace(/\\./gu, "");
  return [...before].reduce((open, char) => (open ? (char === open ? "" : open) : /["']/u.test(char) ? char : ""), "") !== "";
};

/** Zápis příkazu bez spuštění. Proměnné, které doplní Claude Code, zastoupí obyčejný text. */
function syntaxError(command: string): string | null {
  const filled = command.replace(/\$\{CLAUDE_\w+\}|\$ARGUMENTS(?:\[\d+\])?|\$\d+/gu, "x");
  const { status, stderr, error } = spawnSync("bash", ["-n"], { input: `${filled}\n`, encoding: "utf8" });
  if (error) throw error;
  return status === 0 ? null : (stderr.trim().split("\n")[0] ?? "").replace(/^.*?line \d+: /u, "");
}

export const SKILL_CHECKS: Record<string, Check> = {
  "skill-front": ({ root, file, project, lines }, report) => {
    const front = frontOf(root);
    if (front === null) return report(null, root.children[0]?.type === "yaml" ? "hlavička není platný YAML" : "hlavička `---` není na prvním řádku");
    const isAgent = kindOf(file) === "agent";
    const keys = isAgent ? AGENT_KEYS : isCommand(file) ? COMMAND_KEYS : SKILL_KEYS;
    for (const [key, value] of Object.entries(front)) {
      const test = Object.hasOwn(keys, key) ? keys[key] : undefined;
      const problem = test ? test(value) : "takový klíč neexistuje";
      if (problem) report(keyLine(lines, key), `${key}: ${problem}`);
    }
    for (const key of isAgent ? ["name", "description"] : isCommand(file) ? ["description"] : ["name", "description"]) if (!(key in front)) report(null, `chybí \`${key}\``);
    if (isAgent) return;
    const folder = skillFolder(file)?.split("/").at(-1);
    if (folder && "name" in front && front.name !== folder) report(keyLine(lines, "name"), `name: má být ${folder} jako složka`);
    const size = [...`${front.description ?? ""}${front.when_to_use ?? ""}`].length;
    if (size > MAX_DESCRIPTION) report(keyLine(lines, "description"), `description: i s \`when_to_use\` má ${size} znaků, limit ${MAX_DESCRIPTION}`);
    for (const key of ["agent", "background"]) if (key in front && front.context !== "fork") report(keyLine(lines, key), `${key}: platí jen s \`context: fork\``);
    if (typeof front.agent === "string" && !agentExists(front.agent, project)) report(keyLine(lines, "agent"), `agent: ${front.agent} není vestavěný ani v \`.claude/agents/\``);
    for (const path of rulePaths(root).flatMap(expandBraces)) if (!isLivePattern(path, project)) report(keyLine(lines, "paths"), `paths: ${path} nic nenajde`);
  },

  "skill-variable": ({ root, file, project, lines }, report) => {
    const start = bodyStart(root);
    const isSkill = kindOf(file) === "skill";
    if (!isSkill) {
      // V ostatních souborech se nic nedoplní. Samotný název proměnné ve větě nevadí.
      for (const [index, row] of lines.entries()) for (const [found] of row.matchAll(/\$\{CLAUDE_\w+\}\/[^\s"'`]*/gu)) report(at(index + 1), `${found} se doplní jen v SKILL.md`);
      return;
    }
    const front = frontOf(root) ?? {};
    const names = argumentsOf(front.arguments);
    const used = new Set<string>();
    for (const [index, row] of lines.entries()) {
      const isBody = index >= start;
      if (!isBody && !/^(?:allowed-tools:|\s+-)/u.test(row)) continue;
      const where = at(index + 1);
      for (const [found, name = "", path = ""] of row.matchAll(/\$\{([^}]*)\}((?:\/[^\s"'`),;*]+)*)/gu)) {
        if (/^CLAUDE_PLUGIN_(?:ROOT|DATA)$/u.test(name)) report(where, `\${${name}} platí jen ve skillu z pluginu`);
        else if (/^CLAUDE_/u.test(name) ? !SKILL.includes(name) : /^user_config\./u.test(name)) report(where, `\${${name}} neexistuje`);
        else if (/^(?:ARGUMENTS(?:\[.*\])?|\d+)$/u.test(name) || names.includes(name)) report(where, `\${${name}} se nedoplní, argument se píše bez závorek: $${name}`);
        else if (!isBody && !/^CLAUDE_(?:SKILL|PROJECT)_DIR$/u.test(name)) report(where, `${found} se v hlavičce nedoplní`);
        const base = name === "CLAUDE_SKILL_DIR" ? skillFolder(file) : name === "CLAUDE_PROJECT_DIR" ? "." : null;
        const target = base === null || path === "" ? null : base === "." ? path.slice(1) : `${base}${path}`;
        if (target !== null && !exists(project, target.replace(/[.:/]+$/u, ""))) report(where, `${found} neexistuje`);
      }
      for (const [, name] of row.matchAll(/\$(CLAUDE_\w+)/gu)) report(where, `$${name} se nedoplní, patří do závorek: \${${name}}`);
      for (const [found, inside] of row.matchAll(/(?<!\\)\$ARGUMENTS\[([^\]]*)\]/gu)) if (!/^\d+$/u.test(inside ?? "")) report(where, `${found} nemá v závorce číslo, první argument je $ARGUMENTS[0]`);
      for (const name of names) if (isBody && new RegExp(`(?<!\\\\)\\$${name}(?!\\w)`, "u").test(row)) used.add(name);
    }
    for (const name of names) if (!used.has(name)) report(keyLine(lines, "arguments"), `argument $${name} se nikde nepoužije`);
  },

  "skill-command": ({ root, file, project, lines }, report) => {
    const front = frontOf(root) ?? {};
    const { commands, problems } = injectedOf(lines, bodyStart(root));
    for (const { text: note, line } of problems) report(at(line), note);
    // Zápis PowerShellu tu není čím ověřit.
    const isBash = front.shell !== "powershell";
    const rules = toolsOf(front["allowed-tools"]) ?? [];
    const folder = skillFolder(file);
    for (const { text: command, line } of commands) {
      const where = at(line);
      if (command.trim() === "") {
        report(where, "příkaz je prázdný");
        continue;
      }
      if (!isBash) continue;
      const wrong = syntaxError(command);
      if (wrong !== null) {
        report(where, `bash příkaz nepřečte: ${wrong}`);
        continue;
      }
      for (const found of command.matchAll(/\$\{CLAUDE_(?:SKILL|PROJECT)_DIR\}/gu)) if (!isQuoted(command, found.index)) report(where, `${found[0]} není v uvozovkách, mezera v cestě by příkaz rozdělila`);
      for (const part of splitCommand(command)) {
        if (!isAllowed(part, rules)) report(where, `\`allowed-tools\` nepovoluje: ${part}`);
        for (const word of part.split(/\s+/u).map((item) => item.replace(/^["']|["']$/gu, ""))) {
          const isLocal = /^\.{1,2}\//u.test(word) || (word.includes("/") && folder !== null && exists(project, `${folder}/${word}`));
          if (isLocal) report(where, `${word} závisí na složce, ve které session zrovna je`);
        }
      }
    }
  },
};
