import { posix } from "node:path";

/** Cíl zapsaný v souboru jako cesta od kořene. Cíl mimo projekt začíná `..`. */
export const resolveFrom = (file: string, target: string): string => posix.join(posix.dirname(file), target).replace(/(?<=.)\/$/u, "");

/** `src/{a,b}/*.rs` rozepíše na vzory bez složených závorek. Mrtvá varianta by se jinak schovala za živou. */
export function expandBraces(pattern: string): string[] {
  const group = /\{([^{}]*)\}/u.exec(pattern);
  if (!group) return [pattern];
  return group[1].split(",").flatMap((part) => expandBraces(pattern.slice(0, group.index) + part + pattern.slice(group.index + group[0].length)));
}

/** Složka ve vzoru znamená i všechno v ní. */
export const globsOf = (pattern: string): Bun.Glob[] => [pattern, `${pattern.replace(/\/$/u, "")}/**`].map((glob) => new Bun.Glob(glob));
