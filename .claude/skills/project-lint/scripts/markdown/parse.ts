import markdown from "@eslint/markdown";
import type { Node, Parent, Root, Text } from "mdast";
import { resolveFrom } from "../project/paths.ts";
import { exists, type Project } from "../project/project.ts";

/** Rozbor markdownu stejným parserem, jaký používá ESLint. */

const cache = new Map<string, Root>();

export function parseMarkdown(text: string): Root {
  const known = cache.get(text);
  if (known) return known;
  const result = markdown.languages.gfm.parse({ body: text, path: "", physicalPath: "", bom: false }, { languageOptions: { frontmatter: "yaml" } });
  if (!result.ok) throw new Error(result.errors[0]?.message);
  cache.set(text, result.ast as Root);
  return result.ast as Root;
}

/** Všechny uzly daného druhu, i vnořené. */
export function nodesOf<T extends Node>(node: Node, type: T["type"]): T[] {
  const own = node.type === type ? [node as T] : [];
  return [...own, ...("children" in node ? (node as Parent).children.flatMap((child) => nodesOf<T>(child, type)) : [])];
}

export interface Import {
  target: string;
  node: Text;
  /** Pozice zavináče v textu uzlu. */
  index: number;
}

/** Importy `@cesta` tak, jak jsou zapsané. Claude Code je čte jen v textu, v kódu a ve zpětných apostrofech ne. */
export const importsOf = (root: Node, file: string, project: Project): Import[] =>
  nodesOf<Text>(root, "text").flatMap((node) =>
    [...node.value.matchAll(/(?<=^|[\s(])@((?:\\ |[^\s`()])+)/gu)].flatMap((match) => {
      const target = (match[1] ?? "").replace(/[.,;:]+$/u, "").replace(/\\ /gu, " ").replace(/#.*$/u, "");
      return /[/.]/u.test(target) || exists(project, resolveFrom(file, target)) ? [{ target, node, index: match.index }] : [];
    }),
  );

/** Místní cíle odkazů jako cesty od kořene. */
export const linksOf = (root: Root, file: string): string[] =>
  ["link", "definition"].flatMap((type) => nodesOf<Node & { url: string }>(root, type)).flatMap(({ url }) => {
    const path = url.replace(/[?#].*$/u, "");
    if (path === "" || /^(?:[a-z][a-z\d+.-]*:|[/~])/iu.test(path)) return [];
    try {
      return [resolveFrom(file, decodeURI(path))];
    } catch {
      return [resolveFrom(file, path)];
    }
  });

export type Front = Record<string, unknown>;

/** Hlavička jako objekt. Null, když chybí, nebo když ji YAML nepřečte: Claude Code pak nepoužije žádný klíč. */
export function frontOf(root: Root): Front | null {
  const front = root.children[0];
  if (front?.type !== "yaml") return null;
  try {
    const data: unknown = Bun.YAML.parse(front.value);
    return typeof data === "object" && data !== null && !Array.isArray(data) ? (data as Front) : null;
  } catch {
    return null;
  }
}

/** Vzory z `paths` ve frontmatteru pravidla. */
export function rulePaths(root: Root): string[] {
  const { paths } = frontOf(root) ?? {};
  const all = typeof paths === "string" ? paths.split(/,(?![^{]*\})/u) : Array.isArray(paths) ? paths : [];
  return all.map((path) => String(path).trim()).filter(Boolean);
}
