import { appendFile, mkdir, readdir, rename, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';

const isMissing = (error: unknown): boolean => error instanceof Error && 'code' in error && error.code === 'ENOENT';

/**
 * Reads a file as a UTF-8 text.
 *
 * @throws {Error} The file cannot be read.
 */
export const readText = (file: string): Promise<string> => Bun.file(file).text();

/**
 * The file is there.
 */
export const isFile = (file: string): Promise<boolean> => Bun.file(file).exists();

/**
 * Adds a line and `\n` to the end of a file. A missing directory is made only after a write has failed: it is missing only the first time, and mkdir would cost each call otherwise.
 *
 * Each call is one write with `O_APPEND`, so writes of more processes at once do not mix inside a line.
 */
export const appendLine = async (file: string, line: string): Promise<void> => {
  const text = `${line}\n`;

  try {
    await appendFile(file, text);
  } catch (error) {
    if (!isMissing(error)) {
      throw error;
    }

    await mkdir(path.dirname(file), { recursive: true });
    await appendFile(file, text);
  }
};

/**
 * The names of what is in a directory, an empty list for a missing one.
 *
 * @throws {Error} The directory cannot be read.
 */
export const listFiles = async (dir: string): Promise<readonly string[]> => {
  try {
    return await readdir(dir);
  } catch (error) {
    if (isMissing(error)) {
      return [];
    }

    throw error;
  }
};

/**
 * Deletes a file. A missing file is no error, another process may have deleted it.
 */
export const removeFile = (file: string): Promise<void> => rm(file, { force: true });

/**
 * Replaces the content of a file: writes a temporary file next to it and renames it. A rename in one directory is atomic, so Claude Code never reads a half-written file.
 */
export const replaceText = async (file: string, text: string): Promise<void> => {
  const temporary = `${file}.${String(process.pid)}.tmp`;

  try {
    await mkdir(path.dirname(file), { recursive: true });
    await writeFile(temporary, text);
    await rename(temporary, file);
  } catch (error) {
    await rm(temporary, { force: true });
    throw error;
  }
};

/**
 * Runs a program and waits for it, `out` and `err` are all that it wrote. With `isShown` it writes straight to the terminal instead. The program gets the environment of this process with `env` on top.
 */
export const exec = async (
  argv: readonly string[],
  { cwd, env = {}, isShown = false }: { readonly cwd: string; readonly env?: Readonly<Record<string, string>>; readonly isShown?: boolean },
): Promise<{ readonly code: number; readonly err: string; readonly out: string }> => {
  const all = { ...process.env, ...env };

  if (isShown) {
    const shown = Bun.spawn([...argv], { cwd, env: all, stdin: 'ignore', stdout: 'inherit', stderr: 'inherit' });

    return { code: await shown.exited, out: '', err: '' };
  }

  const child = Bun.spawn([...argv], { cwd, env: all, stdin: 'ignore', stdout: 'pipe', stderr: 'pipe' });
  const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);

  return { code, out, err };
};
