import type { Root } from "mdast";

/** Rozbor SKILL.md: hlavička, příkazy spuštěné před načtením a povolené nástroje. */

/** Kde končí hlavička. Řádky textu se počítají od tohoto indexu. */
export const bodyStart = (root: Root): number => (root.children[0]?.type === "yaml" ? (root.children[0].position?.end.line ?? 0) : 0);

export interface Injected {
  text: string;
  /** Číslo řádku, na kterém příkaz začíná. */
  line: number;
}

/**
 * Příkazy, které Claude Code spustí a nahradí výstupem: ```` ```! ```` a !`příkaz` na začátku řádku nebo za mezerou.
 *
 * Řádkový tvar se hledá v holém textu i uvnitř jiných bloků, dokumentace pro ně žádnou výjimku nemá.
 */
export function injectedOf(lines: string[], from = 0): { commands: Injected[]; problems: Injected[] } {
  const commands: Injected[] = [];
  const problems: Injected[] = [];
  let block: { rows: string[]; line: number } | null = null;
  for (let index = from; index < lines.length; index++) {
    const row = lines[index] ?? "";
    const line = index + 1;
    if (block) {
      if (/^\s*```\s*$/u.test(row)) {
        commands.push({ text: block.rows.join("\n"), line: block.line + 1 });
        block = null;
      } else block.rows.push(row);
      continue;
    }
    if (/^```!\s*$/u.test(row)) {
      block = { rows: [], line };
      continue;
    }
    if (/^\s*(?:`{3,}|~{3,})\s*!/u.test(row)) {
      problems.push({ text: "blok se spustí, jen když je na začátku řádku přesně ```!", line });
      continue;
    }
    for (const [, before, text] of row.matchAll(/(\S?)!`([^`]+)`/gu)) {
      if (!before) commands.push({ text: text ?? "", line });
      // Zavináč v apostrofech a konec věty nejsou pokus o příkaz.
      else if (/[=:"'(\w]/u.test(before)) problems.push({ text: `před !\`${text}\` chybí mezera, příkaz se nespustí`, line });
    }
  }
  if (block) problems.push({ text: "blok ```! není ukončený", line: block.line });
  return { commands, problems };
}

/** Pravidla z `allowed-tools`: text oddělený mezerami nebo čárkami, nebo seznam. Null, když závorky nesedí. */
export function toolsOf(value: unknown): string[] | null {
  if (Array.isArray(value)) {
    const all = value.map((item) => toolsOf(String(item)));
    return all.some((item) => item === null) ? null : all.flatMap((item) => item ?? []);
  }
  const out: string[] = [];
  let depth = 0;
  let rule = "";
  for (const char of String(value ?? "")) {
    if (char === "(") depth++;
    if (char === ")" && --depth < 0) return null;
    if (depth === 0 && /[\s,]/u.test(char)) {
      if (rule) out.push(rule);
      rule = "";
    } else rule += char;
  }
  if (depth !== 0) return null;
  return rule ? [...out, rule] : out;
}

/** Jednotlivé příkazy ze složeného. Práva se kontrolují pro každý zvlášť. */
export function splitCommand(text: string): string[] {
  const out: string[] = [];
  let quote = "";
  let part = "";
  const joined = text.replace(/\\\n\s*/gu, " ");
  for (let index = 0; index < joined.length; index++) {
    const char = joined[index] ?? "";
    if (char === "\\" && quote !== "'") {
      part += char + (joined[++index] ?? "");
      continue;
    }
    if (quote ? char === quote : /["']/u.test(char)) quote = quote ? "" : char;
    const isRedirect = char === "&" && (joined[index - 1] === ">" || joined[index + 1] === ">");
    if (!quote && /[;&|\n]/u.test(char) && !isRedirect) {
      out.push(part);
      part = "";
    } else part += char;
  }
  return [...out, part].map((item) => item.trim()).filter((item) => item !== "" && !item.startsWith("#"));
}

/** Povoluje některé pravidlo `Bash(…)` příkaz? Hvězdička je cokoliv, ` *` a `:*` na konci smí chybět i s argumenty. */
export function isAllowed(command: string, tools: string[]): boolean {
  return tools.some((tool) => {
    if (tool === "Bash") return true;
    const pattern = /^Bash\((.*)\)$/su.exec(tool)?.[1]?.replace(/:\*$/u, " *");
    if (pattern === undefined) return false;
    const source = pattern.replace(/ \*$/u, "").split("*").map((part) => part.replace(/[.+?^$()|[\]\\{}]/gu, "\\$&")).join("[\\s\\S]*");
    return new RegExp(`^${source}${pattern.endsWith(" *") ? "(?:\\s[\\s\\S]*)?" : ""}$`, "u").test(command);
  });
}
