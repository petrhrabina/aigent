import { spawn } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { join } from "node:path";

export interface Output {
  code: number | null;
  text: string;
}

const TIMEOUT = 20_000;

/** Pustí program a počká na něj. */
export function call(args: string[], cwd: string, env: NodeJS.ProcessEnv): Promise<Output> {
  return new Promise((done, fail) => {
    const child = spawn(args[0], args.slice(1), { cwd, env, stdio: ["ignore", "pipe", "pipe"], timeout: TIMEOUT, killSignal: "SIGKILL" });
    let text = "";
    child.stdout.on("data", (part: Buffer) => (text += part.toString()));
    child.stderr.on("data", (part: Buffer) => (text += part.toString()));
    child.on("error", fail);
    child.on("close", (code) => done({ code, text }));
  });
}

/** Zpracuje vše, naráz nejvýš tolik položek, kolik je procesorů. */
export async function inParallel<T, R>(all: T[], work: (item: T) => Promise<R>): Promise<R[]> {
  const out: R[] = [];
  let next = 0;
  await Promise.all(Array.from({ length: availableParallelism() }, async () => {
    for (let i = next++; i < all.length; i = next++) out[i] = await work(all[i]);
  }));
  return out;
}

/** Prostředí pro Task. Git hook předává svůj repozitář v proměnných, ty sem nepatří. */
export function cleanEnv(temp: string): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env, TASK_TEMP_DIR: join(temp, ".task") };
  for (const name of Object.keys(env)) if (/^(?:GIT_|FORCE_COLOR$)/u.test(name)) delete env[name];
  return env;
}

/** Dočasná složka, po práci se smaže. */
export async function inTemp<T>(work: (folder: string) => Promise<T>): Promise<T> {
  const folder = realpathSync(mkdtempSync(join(tmpdir(), "project-lint-")));
  try {
    return await work(folder);
  } finally {
    rmSync(folder, { recursive: true });
  }
}
