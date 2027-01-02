import type { Kind } from "./project/project.ts";

/**
 * Řádek v tabulce pravidel: pro které soubory platí, jak je nastavené a co s nálezem.
 *
 * Pravidlo se `select` je vestavěné `no-restricted-syntax` pod vlastním jménem, aby šlo vypnout a vysvětlit samostatně.
 */
export interface RuleEntry {
  kinds: Kind[];
  select?: string[];
  options?: (kind: Kind) => unknown[];
  /** Jen s `--web`, protože potřebuje síť. */
  web?: true;
  warn?: true;
  what: string;
  fix: string;
}

/** Selektory uzlů, jejichž text odpovídá některému vzoru. Lomítko by v selektoru ukončilo výraz. */
export function has(nodes: string[], ...patterns: RegExp[]): string[] {
  const key = nodes.every((node) => /(?:link|definition|image)$/u.test(node)) ? "url" : "value";
  const tests = patterns.map(({ source, flags }) => `[${key}=/${source.replace(/\\?\//gu, "\\x2f")}/${flags.replace("g", "")}]`);
  return nodes.map((node) => `${node}:matches(${tests.join(", ")})`);
}
