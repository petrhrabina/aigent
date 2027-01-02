import type { RuleEntry } from "../rule.ts";

/** Pravidla pro skilly, příkazy a agenty. Kód je v checks.ts. */
export const SKILL_RULES: Record<string, RuleEntry> = {
  "skill-front": {
    kinds: ["skill", "agent"],
    what: "Hlavička neodpovídá dokumentaci. Claude Code chybný klíč neohlásí, jen ho nepoužije.",
    fix: "Oprav klíč podle [přehledu hlavičky](https://code.claude.com/docs/en/skills#frontmatter-reference), u agenta podle [dokumentace agentů](https://code.claude.com/docs/en/sub-agents). Názvy ani hodnoty nehádej.",
  },
  "skill-variable": {
    kinds: ["skill", "agent", "extra", "rule"],
    what: "Proměnnou Claude Code nedoplní, nebo míří na soubor, který není. Agent i shell dostanou nesmyslnou cestu.",
    fix: "Doplní se `${CLAUDE_SKILL_DIR}`, `${CLAUDE_PROJECT_DIR}`, `${CLAUDE_SESSION_ID}`, `${CLAUDE_EFFORT}`, `$ARGUMENTS`, `$ARGUMENTS[0]`, `$0` a `$nazev` z `arguments`. V `allowed-tools` jen první dvě. Jinde než v SKILL.md napiš cestu od kořene projektu.",
  },
  "skill-command": {
    kinds: ["skill"],
    what: "Příkaz spouštěný při načtení skillu je chybný. Když selže nebo není povolený, skill se nenačte vůbec.",
    fix: "Blok začíná přesně ```` ```! ````, řádkový tvar !`příkaz` stojí na začátku řádku nebo za mezerou. Každou část příkazu povol v `allowed-tools`, třeba `Bash(git status *)`. Cestu ke skriptu začni proměnnou v uvozovkách: `\"${CLAUDE_SKILL_DIR}/scripts/x.ts\"`.",
  },
};
