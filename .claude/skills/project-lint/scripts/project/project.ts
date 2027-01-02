import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, posix, resolve } from "node:path";
import { expandBraces, globsOf } from "./paths.ts";

export interface Finding {
  rule: string;
  line: number;
  excerpt: string;
}

export interface FileFinding extends Finding {
  file: string;
}

/**
 * `doc` je dokument, u kterého se hlídá jen velikost, odkazy, cesty a názvy úloh. `taskfile` je kořenový Taskfile, který
 * se načte do každé session, a `included` vložený. `skill` je SKILL.md i příkaz z `.claude/commands/`, `extra` každý
 * další markdown v `.claude/`, třeba soubory vedle SKILL.md.
 */
export type Kind = "claude" | "readme" | "rule" | "skill" | "agent" | "extra" | "doc" | "taskfile" | "included";

/** Soubory, které projekt mít musí. Ostatní se kontrolují, když existují. */
export const REQUIRED = ["CLAUDE.md", "README.md", "Taskfile.yml"];

/** Projekt tak, jak ho vidí git. Všechny cesty jsou od kořene, kořen sám je `.`. */
export interface Project {
  files: ReadonlySet<string>;
  dirs: ReadonlySet<string>;
  read(path: string): string;
  /** Ignoruje cestu git? Takový soubor vzniká až za běhu a jinde není. */
  ignored(path: string): boolean;
  /** Název z Cargo.toml. */
  name: string | null;
}

export function kindOf(file: string): Kind {
  if (/\.ya?ml$/u.test(file)) return file === "Taskfile.yml" ? "taskfile" : "included";
  if (file === "CLAUDE.md") return "claude";
  if (file === "README.md") return "readme";
  if (!file.startsWith(".claude/")) return "doc";
  if (file.startsWith(".claude/rules/")) return "rule";
  if (file.startsWith(".claude/agents/")) return "agent";
  return file.startsWith(".claude/commands/") || /^\.claude\/skills\/[^/]+\/SKILL\.md$/u.test(file) ? "skill" : "extra";
}

/** Složka skillu, do kterého soubor patří. */
export const skillFolder = (file: string): string | null => /^\.claude\/skills\/[^/]+(?=\/)/u.exec(file)?.[0] ?? null;

/** Nejvyšší počet řádků. Frontmatter se nepočítá. */
export const MAX_LINES: Record<Kind, number> = { claude: 20, readme: 50, taskfile: 120, included: 300, rule: 5, skill: 100, agent: 100, extra: 200, doc: 200 };
export const MAX_WIDTH = 120;

export const exists = (project: Project, path: string): boolean => project.files.has(path) || project.dirs.has(path);

export function isLivePattern(pattern: string, project: Project): boolean {
  const globs = globsOf(pattern);
  return [...project.files].some((file) => globs.some((glob) => glob.match(file)));
}

/** Míří vzory dohromady na každý soubor projektu? Takové pravidlo se načte při jakékoliv práci. */
export function coversProject(patterns: string[], project: Project): boolean {
  const globs = patterns.flatMap(expandBraces).flatMap(globsOf);
  return [...project.files].every((file) => globs.some((glob) => glob.match(file)));
}

function projectName(cargo: string): string | null {
  const manifest = Bun.TOML.parse(cargo) as { package?: { name?: unknown }; workspace?: { metadata?: { name?: unknown } } };
  const name = manifest.workspace?.metadata?.name ?? manifest.package?.name;
  return typeof name === "string" && name.trim() !== "" ? name.trim() : null;
}

export function createProject(list: Iterable<string>, read: (path: string) => string, ignored: (path: string) => boolean): Project {
  const files = new Set(list);
  const dirs = new Set(["."]);
  for (const file of files) for (let dir = posix.dirname(file); !dirs.has(dir); dir = posix.dirname(dir)) dirs.add(dir);
  const text = (path: string): string => (files.has(path) ? read(path) : "");
  return {
    files,
    dirs,
    read,
    ignored,
    name: projectName(text("Cargo.toml")),
  };
}

/** Kořen repozitáře nebo worktree, ve kterém skript běží. */
export function findRoot(from: string): string {
  for (let dir = resolve(from); ; dir = dirname(dir)) {
    if (existsSync(join(dir, ".git"))) return dir;
    if (dirname(dir) === dir) throw new Error(`${from} není v repozitáři gitu`);
  }
}

export function loadProject(root: string): Project {
  // Git hook předává svůj repozitář v GIT_DIR, tady rozhoduje složka.
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_")));
  const git = (...args: string[]): { status: number | null; stdout: string; stderr: string } => spawnSync("git", ["-C", root, ...args], { encoding: "utf8", maxBuffer: 1 << 28, env });
  const listed = git("ls-files", "-z", "--cached", "--others", "--exclude-standard");
  if (listed.status !== 0) throw new Error(`git ls-files: ${listed.stderr.trim()}`);
  // Smazaný soubor je v gitu až do commitu.
  const files = listed.stdout.split("\0").filter((path) => path !== "" && existsSync(join(root, path)));
  return createProject(files, (path) => readFileSync(join(root, path), "utf8"), (path) => git("check-ignore", "-q", "--", path).status === 0);
}
