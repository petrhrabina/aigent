import type { Project } from "../project/project.ts";
import { PLACEHOLDER } from "./neutralize.ts";
import { dict } from "./parse.ts";
import { call } from "./process.ts";

/** Jména, která smí příkaz `cargo` použít. */
export interface Workspace {
  packages: Set<string>;
  targets: Record<string, Set<string>>;
  profiles: Set<string>;
}

export async function readWorkspace(root: string, project: Project, env: NodeJS.ProcessEnv): Promise<Workspace> {
  const { code, text } = await call(["cargo", "metadata", "--no-deps", "--offline", "--quiet", "--format-version", "1"], root, env);
  if (code !== 0) throw new Error(`cargo metadata: ${text.trim()}`);
  const metadata = JSON.parse(text.slice(text.indexOf("{"))) as { packages: { name: string; targets: { name: string; kind: string[] }[] }[] };
  const targets: Workspace["targets"] = { bin: new Set(), example: new Set(), test: new Set(), bench: new Set() };
  for (const target of metadata.packages.flatMap((item) => item.targets)) for (const kind of target.kind) targets[kind]?.add(target.name);
  const locked = project.files.has("Cargo.lock") ? [...project.read("Cargo.lock").matchAll(/^name = "([^"]+)"$/gmu)].map(([, name]) => name) : [];
  const profiles = ["Cargo.toml", ".cargo/config.toml"].filter((file) => project.files.has(file)).flatMap((file) => Object.keys(dict(dict(Bun.TOML.parse(project.read(file))).profile)));
  return { packages: new Set([...metadata.packages.map(({ name }) => name), ...locked]), targets, profiles: new Set(["dev", "release", "test", "bench", ...profiles]) };
}

/** Názvy v příkazu `cargo`, které ve workspace nejsou. */
export function cargoProblems(command: string, workspace: Workspace): string[] {
  return command.split(/&&|\|\||[;|\n]/u).flatMap((part) => {
    const words: string[] = part.match(/(?:"[^"]*"|'[^']*'|[^\s"'])+/gu) ?? [];
    while (/^\w+=/u.test(words[0] ?? "")) words.shift();
    if (words[0] !== "cargo" || words.some((word) => word.startsWith("--manifest-path"))) return [];
    const end = words.indexOf("--");
    const args = end < 0 ? words : words.slice(0, end);
    const value = (...flags: string[]): string[] =>
      args.flatMap((word, i) => (flags.includes(word) ? [args[i + 1] ?? ""] : flags.flatMap((flag) => (flag.startsWith("--") && word.startsWith(`${flag}=`) ? [word.slice(flag.length + 1)] : []))))
        .filter((name) => /^[\w-]+$/u.test(name) && name !== PLACEHOLDER);
    const missing = (what: string, names: string[], known: ReadonlySet<string>): string[] => names.filter((name) => !known.has(name)).map((name) => `${what} ${name}`);
    const sub = args.find((word, i) => i > 0 && !/^[-+]/u.test(word)) ?? "";
    // `-p` a `--profile` znamenají v ostatních podpříkazech něco jiného.
    const own = ["build", "check", "clippy", "run", "test", "bench", "doc"].includes(sub);
    return [
      ...missing("crate", [...value("--package", "--exclude"), ...(own ? value("-p") : [])], workspace.packages),
      ...Object.entries(workspace.targets).flatMap(([kind, known]) => missing(kind, own || sub === "nextest" ? value(`--${kind}`) : [], known)),
      ...missing("profil", [...value("--cargo-profile"), ...(own ? value("--profile") : [])], workspace.profiles),
    ];
  });
}
