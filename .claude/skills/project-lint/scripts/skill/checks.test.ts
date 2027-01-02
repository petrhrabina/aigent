import { expect, test } from "bun:test";
import { testRule, type Case, type Files } from "../testing.ts";
import { injectedOf, isAllowed, splitCommand, toolsOf } from "./parse.ts";

const FILES: Files = {
  "README.md": "# Shop\n",
  "src/a.ts": "",
  ".claude/skills/demo/scripts/run.ts": "",
  ".claude/skills/demo/reference.md": "",
  ".claude/agents/reviewer.md": "---\nname: reviewer\ndescription: Projde změny\n---\n",
};
const HEAD = "name: demo\ndescription: Ukázka\n";
const RUN = 'bun "${CLAUDE_SKILL_DIR}/scripts/run.ts"';
const ALLOW = `allowed-tools: Bash(${RUN} *)\n`;
const skill = (head: string, body = "Text.\n"): string => `---\n${HEAD}${head}---\n\n${body}`;

const on = (file: string) => (name: string, cases: Record<string, Case>): void => testRule(name, file, FILES, cases);
const demo = on(".claude/skills/demo/SKILL.md");
const ok = (codes: string[], wrap = (code: string): string => code): Record<string, Case> => Object.fromEntries(codes.map((code) => [`v pořádku: ${code}`, { code: wrap(code) }]));
const bad = (codes: Record<string, string>, wrap = (code: string): string => code): Record<string, Case> => Object.fromEntries(Object.entries(codes).map(([code, error]) => [`nález: ${code}`, { code: wrap(code), errors: [error] }]));
const head = (line: string): string => skill(`${line}\n`);

demo("skill-front", {
  ...ok(
    [
      "disable-model-invocation: true", "user-invocable: no", "effort: xhigh", "model: opus", "model: opus[1m]", "model: claude-opus-5-6", "shell: bash", "metadata: { a: 1 }", "context: fork\nagent: reviewer\nbackground: false", "context: fork\nagent: Explore",
      "allowed-tools: Read Grep Bash(git add *)", "disallowed-tools: Bash", "allowed-tools:\n  - Read\n  - mcp__asana__get_task", "arguments: issue format", "arguments: [issue]", 'argument-hint: "[issue]"', "paths: src/**", "hooks:\n  PreToolUse:\n    - matcher: Bash",
    ],
    head,
  ),
  ...bad(
    {
      "allowed_tools: Read": "allowed_tools: takový klíč neexistuje",
      "disable-model-invocation: ano": "disable-model-invocation: má být `true` nebo `false`",
      "effort: huge": "effort: má být low, medium, high, xhigh, max",
      "model: gpt": "model: není název modelu, použij třeba `opus` nebo `claude-opus-5-6`",
      "context: inline": "context: má být fork",
      "agent: Explore": "agent: platí jen s `context: fork`",
      "context: fork\nagent: gone": "agent: gone není vestavěný ani v `.claude/agents/`",
      "allowed-tools: Bash(git add *": "allowed-tools: nesedí závorky",
      "allowed-tools: bash(ls)": "allowed-tools: `bash(ls)` nemá tvar `Nástroj` nebo `Nástroj(vzor)`",
      "allowed-tools: Read Bash(*)": "allowed-tools: `Bash` bez vzoru povolí každý příkaz",
      "argument-hint: [issue]": "argument-hint: dej do uvozovek, hranaté závorky jsou v YAML seznam",
      "paths: gone/**": "paths: gone/** nic nenajde",
      "hooks:\n  BeforeTool: []": "hooks: událost BeforeTool neexistuje",
      [`when_to_use: ${"x".repeat(1_531)}`]: "description: i s `when_to_use` má 1537 znaků, limit 1536",
    },
    head,
  ),
  "jiné jméno": { code: "---\nname: jiny\ndescription: a\n---\n", errors: ["name: má být demo jako složka"] },
  "bez popisu": { code: "---\nname: demo\n---\n", errors: ["chybí `description`"] },
  "bez hlavičky": { code: "# Demo\n", errors: ["hlavička `---` není na prvním řádku"] },
  "hlavička až na 2. řádku": { code: `\n---\n${HEAD}---\n`, errors: 1 },
  "neplatný YAML": { code: "---\nname: [demo\n---\n", errors: ["hlavička není platný YAML"] },
});
on(".claude/commands/fix.md")("skill-front", {
  příkaz: { code: "---\ndescription: a\n---\nText.\n" },
  "jméno se bere ze souboru": { code: "---\nname: fix\ndescription: a\n---\n", errors: ["name: takový klíč neexistuje"] },
});
on(".claude/agents/x.md")("skill-front", {
  agent: { code: "---\nname: x\ndescription: a\ntools: Read, Grep\npermissionMode: plan\nmaxTurns: 5\n---\n" },
  "klíč ze skillu": { code: "---\nname: x\ndescription: a\nallowed-tools: Read\n---\n", errors: ["allowed-tools: takový klíč neexistuje"] },
  "bez popisu": { code: "---\nname: x\n---\n", errors: ["chybí `description`"] },
});

const body = (text: string): string => skill("", `${text}\n`);
demo("skill-variable", {
  ...ok(["`${CLAUDE_SKILL_DIR}/scripts/run.ts` a ${CLAUDE_PROJECT_DIR}/src/a.ts.", "${CLAUDE_SESSION_ID} ${CLAUDE_EFFORT}", "$ARGUMENTS $ARGUMENTS[0] $1 \\$1.00", "`echo $HOME ${HOME}`"], body),
  ...bad(
    {
      "${CLAUDE_SKILLS_DIR}": "${CLAUDE_SKILLS_DIR} neexistuje",
      "$CLAUDE_SKILL_DIR/scripts/run.ts": "$CLAUDE_SKILL_DIR se nedoplní, patří do závorek: ${CLAUDE_SKILL_DIR}",
      "${CLAUDE_PLUGIN_ROOT}/x": "${CLAUDE_PLUGIN_ROOT} platí jen ve skillu z pluginu",
      "${CLAUDE_SKILL_DIR}/scripts/gone.ts": "${CLAUDE_SKILL_DIR}/scripts/gone.ts neexistuje",
      "${CLAUDE_PROJECT_DIR}/gone/": "${CLAUDE_PROJECT_DIR}/gone/ neexistuje",
      "${ARGUMENTS}": "${ARGUMENTS} se nedoplní, argument se píše bez závorek: $ARGUMENTS",
      "$ARGUMENTS[první]": "$ARGUMENTS[první] nemá v závorce číslo, první argument je $ARGUMENTS[0]",
    },
    body,
  ),
  "pojmenovaný argument": { code: skill("arguments: issue\n", "Oprav $issue.\n") },
  "nepoužitý argument": { code: skill("arguments: issue format\n", "Oprav $issue.\n"), errors: ["argument $format se nikde nepoužije"] },
  "argument v závorkách": { code: skill("arguments: issue\n", "$issue ${issue}\n"), errors: ["${issue} se nedoplní, argument se píše bez závorek: $issue"] },
  "překlep v allowed-tools": { code: skill('allowed-tools: Bash(bun "${CLAUDE_SKILL_DIR}/scripts/gone.ts" *)\n'), errors: ["${CLAUDE_SKILL_DIR}/scripts/gone.ts neexistuje"] },
  "proměnná, která v allowed-tools neplatí": { code: skill("allowed-tools: Bash(echo ${CLAUDE_EFFORT})\n"), errors: ["${CLAUDE_EFFORT} se v hlavičce nedoplní"] },
});
on(".claude/skills/demo/reference.md")("skill-variable", {
  "jen název": { code: "`${CLAUDE_SKILL_DIR}` je složka skillu.\n" },
  cesta: { code: "Spusť `${CLAUDE_SKILL_DIR}/scripts/run.ts`.\n", errors: ["${CLAUDE_SKILL_DIR}/scripts/run.ts se doplní jen v SKILL.md"] },
});

const block = (text: string): string => skill(ALLOW, `\`\`\`!\n${text}\n\`\`\`\n`);
demo("skill-command", {
  ...ok([RUN, `${RUN} --fix`, `${RUN} a && ${RUN} b`, `# poznámka\n${RUN} \\\n  --fix`], block),
  ...bad(
    {
      "git status": "`allowed-tools` nepovoluje: git status",
      [`${RUN} && rm -r x`]: "`allowed-tools` nepovoluje: rm -r x",
      "": "příkaz je prázdný",
    },
    block,
  ),
  "chyba v bashi": { code: block(`if ${RUN}; then`), errors: 1 },
  "neukončené uvozovky": { code: block('bun "x'), errors: 1 },
  "cesta bez uvozovek": { code: skill("allowed-tools: Bash(bun *)\n", "!`bun ${CLAUDE_SKILL_DIR}/scripts/run.ts`\n"), errors: ["${CLAUDE_SKILL_DIR} není v uvozovkách, mezera v cestě by příkaz rozdělila"] },
  "cesta podle aktuální složky": { code: skill("allowed-tools: Bash(bun *)\n", "!`bun scripts/run.ts`\n"), errors: ["scripts/run.ts závisí na složce, ve které session zrovna je"] },
  "řádkový tvar": { code: skill("allowed-tools: Bash(git status)\n", "Stav: !`git status`\n") },
  "chybí mezera": { code: skill("", "Stav:!`git status`\n"), errors: ["před !`git status` chybí mezera, příkaz se nespustí"] },
  "jazyk za vykřičníkem": { code: skill("", "```!bash\nls\n```\n"), errors: ["blok se spustí, jen když je na začátku řádku přesně ```!"] },
  "neukončený blok": { code: skill("", "```!\nls\n"), errors: ["blok ```! není ukončený"] },
  "obyčejný blok se nespouští": { code: skill("", "```sh\nls\n```\n") },
});

test("rozbor příkazů a povolených nástrojů", () => {
  expect(splitCommand("a 'x && y' | b 2>&1; c \\\n  d\n# e\nf || g")).toEqual(["a 'x && y'", "b 2>&1", "c  d", "f", "g"]);
  expect(toolsOf("Read, Bash(git add *) Bash(bun \"a b\" *)")).toEqual(["Read", "Bash(git add *)", 'Bash(bun "a b" *)']);
  expect(["ls", "ls -a", "lsof"].map((command) => isAllowed(command, ["Bash(ls *)"]))).toEqual([true, true, false]);
  expect(["ls -a", "lsof"].map((command) => isAllowed(command, ["Bash(ls:*)"]))).toEqual([true, false]);
  expect([isAllowed("lsof", ["Bash(ls*)"]), isAllowed("ls", ["Read"]), isAllowed("git push", ["Bash(git status)"])]).toEqual([true, false, false]);
  expect(injectedOf(["`!` a `b`", "Pozor! `ls`"])).toEqual({ commands: [], problems: [] });
});
